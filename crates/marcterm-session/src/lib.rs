//! Persistent PTY sessions with ordered replay and generation-checked ownership.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

pub use marcterm_protocol::{SharedTerminalEvent, TerminalEvent, TerminalSize};
use rand::{RngCore, rngs::OsRng};

use crate::terminal::TerminalState;

mod process;
mod resume;
mod terminal;

pub use process::{ForegroundProcess, ResumeProcess};
use resume::ResumeReader;
pub use resume::{ResumeReport, ResumeSnapshot};

const HISTORY_BYTES: usize = 1024 * 1024;
const HISTORY_EVENTS: usize = 4096;

#[derive(Clone, Deserialize)]
pub struct CreateSession {
    pub shell: Option<String>,
    pub cwd: Option<PathBuf>,
    #[serde(default = "default_rows")]
    pub rows: u16,
    #[serde(default = "default_columns")]
    pub columns: u16,
}

fn default_rows() -> u16 {
    24
}
fn default_columns() -> u16 {
    80
}

#[derive(Serialize)]
pub struct SessionInfo {
    pub id: String,
    pub cwd: PathBuf,
    pub rows: u16,
    pub columns: u16,
    pub controller_attached: bool,
    pub root_is_shell: bool,
    pub exited: bool,
    pub exit_code: Option<u32>,
    pub first_sequence: u64,
    pub next_sequence: u64,
}

struct History {
    terminal: TerminalState,
    events: VecDeque<TerminalEvent>,
    bytes: usize,
    next_sequence: u64,
    size: TerminalSize,
    exit: ExitPhase,
}

#[derive(Clone, Copy)]
enum ExitPhase {
    Running,
    AwaitingOutputEnd(u32),
    AwaitingExitCode,
    Published(u32),
}

enum ExitSignal {
    OutputEnded,
    ProcessExited(u32),
}

impl ExitPhase {
    fn receive(&mut self, signal: ExitSignal) -> Option<u32> {
        *self = match (*self, signal) {
            (Self::Running, ExitSignal::OutputEnded) => Self::AwaitingExitCode,
            (Self::Running, ExitSignal::ProcessExited(code)) => Self::AwaitingOutputEnd(code),
            (Self::AwaitingOutputEnd(code), ExitSignal::OutputEnded)
            | (Self::AwaitingExitCode, ExitSignal::ProcessExited(code)) => {
                *self = Self::Published(code);
                return Some(code);
            }
            _ => return None,
        };
        None
    }

    fn code(self) -> Option<u32> {
        match self {
            Self::Published(code) | Self::AwaitingOutputEnd(code) => Some(code),
            Self::Running | Self::AwaitingExitCode => None,
        }
    }

    fn published(self) -> bool {
        matches!(self, Self::Published(_))
    }
}

pub struct Session {
    root_pid: Option<u32>,
    root_is_shell: bool,
    resume_report: Mutex<Option<ResumeReport>>,
    resume_changed: tokio::sync::watch::Sender<()>,
    pub id: String,
    cwd: PathBuf,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    history: Mutex<History>,
    events: broadcast::Sender<Arc<SharedTerminalEvent>>,
    control: Mutex<ControlState>,
    control_changed: tokio::sync::watch::Sender<()>,
}

#[derive(Default)]
struct ControlState {
    generation: u64,
    owner: Option<u64>,
}

impl ControlState {
    fn claim(&mut self, replace: bool) -> Result<Option<u64>, String> {
        if self.owner.is_some() && !replace {
            return Ok(None);
        }

        self.generation = self
            .generation
            .checked_add(1)
            .ok_or("Terminal control generation exhausted")?;
        self.owner = Some(self.generation);
        Ok(self.owner)
    }

    fn release(&mut self, generation: u64) -> bool {
        if self.owner != Some(generation) {
            return false;
        }
        self.owner = None;
        true
    }
}

pub struct ControllerLease {
    session: Arc<Session>,
    generation: u64,
    active: AtomicBool,
}

impl ControllerLease {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn revoke(&self) {
        self.active.store(false, Ordering::Release);
        if let Ok(mut state) = self.session.control.try_lock()
            && state.release(self.generation)
        {
            self.session.control_changed.send_replace(());
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
            && self
                .session
                .control
                .lock()
                .is_ok_and(|state| state.owner == Some(self.generation))
    }

    pub fn write(&self, data: &[u8]) -> Result<bool, String> {
        self.apply(|session| session.write(data))
    }

    pub fn resize(&self, size: TerminalSize) -> Result<bool, String> {
        self.apply(|session| session.resize(size))
    }

    fn apply(
        &self,
        operation: impl FnOnce(&Session) -> Result<(), String>,
    ) -> Result<bool, String> {
        let state = self
            .session
            .control
            .lock()
            .map_err(|_| "Terminal control unavailable")?;
        if !self.active.load(Ordering::Acquire) || state.owner != Some(self.generation) {
            return Ok(false);
        }
        operation(&self.session).map(|()| true)
    }
}

impl Drop for ControllerLease {
    fn drop(&mut self) {
        if let Ok(mut state) = self.session.control.lock()
            && state.release(self.generation)
        {
            self.session.control_changed.send_replace(());
        }
    }
}

pub fn validate_size(rows: u16, columns: u16) -> Result<(), String> {
    if rows == 0 || columns == 0 || rows > 1000 || columns > 1000 {
        return Err("Terminal dimensions must be between 1 and 1000".into());
    }
    Ok(())
}

impl Session {
    pub fn create(request: CreateSession) -> Result<Arc<Self>, String> {
        Self::create_command(request, None, Vec::new())
    }

    pub fn create_command(
        request: CreateSession,
        argv: Option<Vec<String>>,
        environment: Vec<(String, String)>,
    ) -> Result<Arc<Self>, String> {
        Self::create_with_resume(request, argv, environment, false)
    }

    pub fn create_with_resume(
        request: CreateSession,
        argv: Option<Vec<String>>,
        environment: Vec<(String, String)>,
        allow_reports: bool,
    ) -> Result<Arc<Self>, String> {
        let root_is_shell = argv.is_none();
        validate_size(request.rows, request.columns)?;
        let cwd = request
            .cwd
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")));
        let cwd = std::fs::canonicalize(cwd).map_err(|error| error.to_string())?;
        if !cwd.is_dir() {
            return Err("Working directory is not a directory".into());
        }
        let mut command = match argv {
            Some(argv) => {
                if argv.is_empty()
                    || argv[0].is_empty()
                    || argv.len() > 256
                    || argv.iter().any(|argument| argument.contains('\0'))
                    || argv.iter().map(String::len).sum::<usize>() > 64 * 1024
                {
                    return Err("Invalid terminal command arguments".into());
                }

                let mut command = CommandBuilder::new(&argv[0]);
                command.args(&argv[1..]);
                command
            }
            None => match request.shell {
                Some(shell) if !shell.is_empty() => CommandBuilder::new(shell),
                Some(_) => return Err("Shell must not be empty".into()),
                None => CommandBuilder::new_default_prog(),
            },
        };
        command.env_remove("MARCTERM_CHECKOUT_SOCKET");
        for (name, value) in environment {
            command.env(name, value);
        }

        command.env_remove(osc7577::TOKEN_ENV);
        let mut resume_reader = if allow_reports && Self::resume_user().is_some() {
            let reader = ResumeReader::new().map_err(|error| error.to_string())?;
            command.env(osc7577::TOKEN_ENV, reader.token());
            Some(reader)
        } else {
            None
        };

        command.cwd(&cwd);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: request.rows,
                cols: request.columns,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| error.to_string())?;
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| error.to_string())?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|error| error.to_string())?;
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| error.to_string())?;
        drop(pair.slave);
        let mut identifier = [0_u8; 32];
        OsRng.fill_bytes(&mut identifier);
        let (events, _) = broadcast::channel(256);
        let session = Arc::new(Self {
            root_pid: child.process_id(),
            root_is_shell,
            resume_report: Mutex::new(None),
            resume_changed: tokio::sync::watch::channel(()).0,
            id: hex::encode(identifier),
            cwd,
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            killer: Mutex::new(child.clone_killer()),
            history: Mutex::new(History {
                terminal: TerminalState::new(request.rows, request.columns),
                events: VecDeque::new(),
                bytes: 0,
                next_sequence: 0,
                size: TerminalSize::new(request.rows, request.columns),
                exit: ExitPhase::Running,
            }),
            events,
            control: Mutex::new(ControlState::default()),
            control_changed: tokio::sync::watch::channel(()).0,
        });
        session.publish(|sequence| TerminalEvent::Resized {
            sequence,
            rows: request.rows,
            columns: request.columns,
        })?;
        let reader_session = session.clone();
        std::thread::spawn(move || {
            let mut buffer = [0_u8; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        let bytes = &buffer[..count];
                        let data = match &mut resume_reader {
                            Some(resume_reader) => resume_reader.advance(&reader_session, bytes),
                            None => bytes.to_vec(),
                        };
                        if data.is_empty() {
                            continue;
                        }
                        if reader_session
                            .publish(|sequence| TerminalEvent::Output { sequence, data })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error) => {
                        if error.raw_os_error() != Some(5)
                            && !matches!(
                                error.kind(),
                                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::UnexpectedEof
                            )
                        {
                            let _ = reader_session.publish(|sequence| TerminalEvent::Error {
                                sequence,
                                message: error.to_string(),
                            });
                        }
                        break;
                    }
                }
            }
            reader_session.finish(ExitSignal::OutputEnded);
        });
        let waiter_session = session.clone();
        std::thread::spawn(move || {
            let code = match child.wait() {
                Ok(status) => status.exit_code(),
                Err(error) => {
                    let _ = waiter_session.publish(|sequence| TerminalEvent::Error {
                        sequence,
                        message: error.to_string(),
                    });
                    1
                }
            };
            waiter_session.finish(ExitSignal::ProcessExited(code));
        });
        Ok(session)
    }

    fn append(&self, history: &mut History, event: TerminalEvent) {
        match &event {
            TerminalEvent::Output { data, .. } => history.terminal.process(data),
            TerminalEvent::Resized { rows, columns, .. } => {
                history.terminal.resize(*rows, *columns);
            }
            _ => {}
        }
        history.next_sequence += 1;
        history.bytes += event.output_bytes();
        history.events.push_back(event.clone());
        while history.bytes > HISTORY_BYTES || history.events.len() > HISTORY_EVENTS {
            if let Some(event) = history.events.pop_front() {
                history.bytes -= event.output_bytes();
            }
        }
        let _ = self.events.send(Arc::new(SharedTerminalEvent::new(event)));
    }

    fn publish(&self, event: impl FnOnce(u64) -> TerminalEvent) -> Result<(), String> {
        let mut history = self
            .history
            .lock()
            .map_err(|_| "Terminal state unavailable")?;
        let event = event(history.next_sequence);
        self.append(&mut history, event);
        Ok(())
    }

    fn finish(&self, signal: ExitSignal) {
        let Ok(mut history) = self.history.lock() else {
            return;
        };
        if let Some(code) = history.exit.receive(signal) {
            let sequence = history.next_sequence;
            self.append(&mut history, TerminalEvent::Exit { sequence, code });
        }
    }

    pub fn is_running(&self) -> bool {
        self.history
            .lock()
            .is_ok_and(|history| history.exit.code().is_none())
    }

    pub fn info(&self) -> Result<SessionInfo, String> {
        let controller_attached = self
            .control
            .lock()
            .map_err(|_| "Terminal control unavailable")?
            .owner
            .is_some();
        let history = self
            .history
            .lock()
            .map_err(|_| "Terminal state unavailable")?;
        Ok(SessionInfo {
            id: self.id.clone(),
            cwd: self.cwd.clone(),
            rows: history.size.rows,
            columns: history.size.columns,
            controller_attached,
            root_is_shell: self.root_is_shell,
            exited: history.exit.code().is_some(),
            exit_code: history.exit.code(),
            first_sequence: history
                .events
                .front()
                .map(TerminalEvent::sequence)
                .unwrap_or(history.next_sequence),
            next_sequence: history.next_sequence,
        })
    }

    pub fn subscribe(
        &self,
        from: u64,
    ) -> Result<
        (
            Vec<TerminalEvent>,
            broadcast::Receiver<Arc<SharedTerminalEvent>>,
        ),
        String,
    > {
        let mut history = self
            .history
            .lock()
            .map_err(|_| "Terminal state unavailable")?;
        let first = history
            .events
            .front()
            .map(TerminalEvent::sequence)
            .unwrap_or(history.next_sequence);
        if from > history.next_sequence {
            return Err("Output sequence is ahead of the session".into());
        }
        let receiver = self.events.subscribe();
        let replay = if from == 0 || from < first {
            let data = history.terminal.snapshot();
            let mut replay = vec![TerminalEvent::Snapshot {
                sequence: history.next_sequence - 1 - u64::from(history.exit.published()),
                rows: history.size.rows,
                columns: history.size.columns,
                data,
            }];
            if history.exit.published()
                && let Some(event) = history.events.back()
            {
                replay.push(event.clone());
            }
            replay
        } else {
            history
                .events
                .iter()
                .filter(|event| event.sequence() >= from)
                .cloned()
                .collect()
        };
        Ok((replay, receiver))
    }

    pub fn control(self: &Arc<Self>) -> Result<ControllerLease, String> {
        self.control_if_available()?
            .ok_or_else(|| "Another client controls this session".into())
    }

    pub fn control_if_available(self: &Arc<Self>) -> Result<Option<ControllerLease>, String> {
        self.claim_control(false)
    }

    pub fn take_control(self: &Arc<Self>) -> Result<ControllerLease, String> {
        self.claim_control(true)?
            .ok_or_else(|| "Could not take terminal control".into())
    }

    pub fn control_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.control_changed.subscribe()
    }

    fn claim_control(self: &Arc<Self>, replace: bool) -> Result<Option<ControllerLease>, String> {
        let mut state = self
            .control
            .lock()
            .map_err(|_| "Terminal control unavailable")?;
        let Some(generation) = state.claim(replace)? else {
            return Ok(None);
        };
        self.control_changed.send_replace(());
        Ok(Some(ControllerLease {
            session: self.clone(),
            generation,
            active: AtomicBool::new(true),
        }))
    }

    pub fn write(&self, data: &[u8]) -> Result<(), String> {
        if data.len() > 65536 {
            return Err("Input exceeds 64 KiB".into());
        }
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| "Terminal input unavailable")?;
        writer
            .write_all(data)
            .and_then(|_| writer.flush())
            .map_err(|error| error.to_string())
    }

    pub fn resize(&self, size: TerminalSize) -> Result<(), String> {
        let TerminalSize {
            rows,
            columns,
            pixel_width,
            pixel_height,
        } = size;
        validate_size(rows, columns)?;
        let master = self.master.lock().map_err(|_| "Terminal unavailable")?;
        let mut history = self
            .history
            .lock()
            .map_err(|_| "Terminal state unavailable")?;
        if history.size == size {
            return Ok(());
        }

        master
            .resize(PtySize {
                rows,
                cols: columns,
                pixel_width,
                pixel_height,
            })
            .map_err(|error| error.to_string())?;
        let previous = std::mem::replace(&mut history.size, size);
        // Pixel-only changes notify the PTY but don't change the replay grid.
        if previous.rows == rows && previous.columns == columns {
            return Ok(());
        }

        let sequence = history.next_sequence;
        self.append(
            &mut history,
            TerminalEvent::Resized {
                sequence,
                rows,
                columns,
            },
        );
        Ok(())
    }

    pub fn terminate(&self) -> Result<(), String> {
        if self.info()?.exited {
            return Ok(());
        }
        self.killer
            .lock()
            .map_err(|_| "Terminal unavailable")?
            .kill()
            .map_err(|error| error.to_string())
    }
}
