use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use marcterm_session::{ResumeProcess, Session};
use serde::{Deserialize, Serialize};

use crate::api::ServerState;
use crate::storage::AtomicFile;
use crate::workspaces::SessionState;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResumeConfig {
    trust: BTreeMap<String, TrustRule>,
    detect: BTreeMap<String, DetectRule>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrustRule {
    command: Vec<String>,
    owner_executable: Option<PathBuf>,
    program_path: Option<PathBuf>,
    #[serde(default)]
    discard_reported_suffix: bool,
    #[serde(default)]
    directories: Vec<PathBuf>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DetectRule {
    #[serde(rename = "match")]
    command: Vec<String>,
    run: Option<Vec<String>>,
    #[serde(default)]
    directories: Vec<PathBuf>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    uid: u32,
    cwd: PathBuf,
    source: Source,
}

pub(crate) struct ResumeLaunch {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum Source {
    Report {
        command: Vec<String>,
        owner_executable: Option<PathBuf>,
    },
    Detection {
        rule: String,
        command: Vec<String>,
        executable: PathBuf,
    },
}

impl ResumeConfig {
    pub(crate) fn enabled(&self) -> bool {
        (!self.trust.is_empty() || !self.detect.is_empty()) && Session::resume_user().is_some()
    }

    pub(crate) fn reports_enabled(&self) -> bool {
        !self.trust.is_empty() && self.enabled()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        for (name, rule) in &self.trust {
            Self::validate_command(name, &rule.command)?;
            if rule.discard_reported_suffix && rule.owner_executable.is_none() {
                return Err(format!(
                    "Resume rule {name} requires owner_executable to discard reported arguments"
                ));
            }
            if rule
                .program_path
                .as_ref()
                .is_some_and(|path| !path.is_absolute())
            {
                return Err(format!(
                    "Resume rule {name} requires an absolute program_path"
                ));
            }
            if rule
                .owner_executable
                .as_ref()
                .is_some_and(|path| !path.is_absolute())
            {
                return Err(format!(
                    "Resume rule {name} requires an absolute owner_executable path"
                ));
            }
        }
        for (name, rule) in &self.detect {
            Self::validate_command(name, &rule.command)?;
            if let Some(run) = &rule.run {
                Self::validate_command(name, run)?;
            }
        }
        Ok(())
    }

    fn validate_command(name: &str, command: &[String]) -> Result<(), String> {
        if command.len() > 64
            || command.iter().map(String::len).sum::<usize>() > 8192
            || command.iter().any(|arg| arg.chars().any(char::is_control))
            || !command.first().is_some_and(|program| {
                !program.is_empty()
                    && !program.starts_with('-')
                    && (Path::new(program).is_absolute() || !program.contains('/'))
            })
        {
            return Err(format!("Invalid command in resume rule {name}"));
        }
        Ok(())
    }

    fn allows_directory(directories: &[PathBuf], cwd: &Path) -> bool {
        directories.is_empty()
            || directories.iter().any(|directory| {
                let directory = if let Ok(relative) = directory.strip_prefix("~") {
                    let Some(home) = dirs::home_dir() else {
                        return false;
                    };
                    home.join(relative)
                } else {
                    directory.clone()
                };
                directory.is_absolute()
                    && directory
                        .canonicalize()
                        .is_ok_and(|directory| cwd.starts_with(directory))
            })
    }

    fn executable(program: &str) -> Option<PathBuf> {
        let path = Path::new(program);
        if path.is_absolute() {
            return Self::canonical_executable(path);
        }
        if program.is_empty() || program.contains('/') {
            return None;
        }
        std::env::split_paths(&std::env::var_os("PATH")?)
            .filter(|directory| directory.is_absolute())
            .find_map(|directory| Self::canonical_executable(&directory.join(program)))
    }

    fn canonical_executable(path: &Path) -> Option<PathBuf> {
        #[cfg(target_os = "linux")]
        rustix::fs::access(path, rustix::fs::Access::EXEC_OK).ok()?;
        path.canonicalize().ok().filter(|path| path.is_file())
    }

    fn launch_path(owner: Option<&Path>) -> Option<String> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::join_paths(
            owner
                .and_then(Path::parent)
                .map(Path::to_path_buf)
                .into_iter()
                .chain(std::env::split_paths(&path).filter(|directory| directory.is_absolute())),
        )
        .ok()?
        .into_string()
        .ok()
    }

    fn process_runs(process: &ResumeProcess, executable: &Path) -> bool {
        if process.executable == executable {
            return true;
        }
        // npm entry points execute as Node processes.
        Self::executable("node").as_ref() == Some(&process.executable)
            && process.argv.get(1).is_some_and(|argument| {
                let path = Path::new(argument);
                path.is_absolute() && path.canonicalize().is_ok_and(|path| path == executable)
            })
    }

    fn trust_matches(rule: &TrustRule, command: &[String], cwd: &Path) -> bool {
        command.len() >= rule.command.len()
            && (rule.discard_reported_suffix || command.len() == rule.command.len())
            && command
                .iter()
                .zip(&rule.command)
                .enumerate()
                .all(|(index, (actual, expected))| {
                    if index != 0 && expected == "{uuid}" {
                        actual.len() == 36
                            && actual.bytes().enumerate().all(|(index, byte)| {
                                if matches!(index, 8 | 13 | 18 | 23) {
                                    byte == b'-'
                                } else {
                                    byte.is_ascii_hexdigit()
                                }
                            })
                    } else {
                        actual == expected
                    }
                })
            && Self::allows_directory(&rule.directories, cwd)
    }

    fn capture(&self, terminal: &Session, report_changed: bool) -> Option<Record> {
        let uid = Session::resume_user()?;
        if !terminal.is_running() {
            return None;
        }
        let snapshot = terminal.resume_snapshot()?;
        let process = snapshot.process;
        if let Some(report) = snapshot.report {
            let (mut command, cwd) = report.command?;
            let Some(cwd) = cwd.canonicalize().ok().filter(|cwd| cwd.is_dir()) else {
                if report_changed {
                    tracing::info!(terminal = %terminal.id, "Resume report rejected: working directory is unavailable");
                }
                return None;
            };
            let mut reason = "command or directory does not match a trust rule";
            let matched_rule = self.trust.values().find_map(|rule| {
                if !Self::trust_matches(rule, &command, &cwd) {
                    return None;
                }
                let Some(executable) = Self::report_executable(rule, &command) else {
                    reason = "trusted program is not executable or is missing from server PATH";
                    return None;
                };
                reason = "foreground executable does not match the trust rule";
                let owner_executable = match &rule.owner_executable {
                    Some(path) => (Self::canonical_executable(path).as_ref()
                        == Some(&process.executable))
                    .then(|| Some(process.executable.clone())),
                    None => Self::process_runs(&process, &executable).then_some(None),
                }?;
                Some((rule.command.len(), owner_executable))
            });
            let Some((trusted_length, owner_executable)) = matched_rule else {
                if report_changed {
                    tracing::info!(terminal = %terminal.id, reason, "Resume report rejected");
                }
                return None;
            };
            command.truncate(trusted_length);
            return Some(Record {
                uid,
                cwd,
                source: Source::Report {
                    command,
                    owner_executable,
                },
            });
        }
        let cwd = process.cwd.canonicalize().ok().filter(|cwd| cwd.is_dir())?;
        self.detect.iter().find_map(|(name, rule)| {
            let program = rule.command.first()?;
            let executable = Self::executable(program)?;
            let matches = process.argv.len() == rule.command.len()
                && process
                    .argv
                    .first()
                    .is_some_and(|arg| arg == program.as_str() || arg == executable.as_os_str())
                && process
                    .argv
                    .iter()
                    .skip(1)
                    .zip(rule.command.iter().skip(1))
                    .all(|(actual, expected)| actual == expected.as_str())
                && process.executable == executable
                && Self::allows_directory(&rule.directories, &cwd);
            matches.then(|| Record {
                uid,
                cwd: cwd.clone(),
                source: Source::Detection {
                    rule: name.clone(),
                    command: rule.command.clone(),
                    executable,
                },
            })
        })
    }

    fn report_executable(rule: &TrustRule, command: &[String]) -> Option<PathBuf> {
        match &rule.program_path {
            Some(path) => Self::canonical_executable(path),
            None => Self::executable(command.first()?),
        }
    }

    fn launch(&self, record: Record) -> Option<ResumeLaunch> {
        if Session::resume_user()? != record.uid {
            return None;
        }
        let cwd = record.cwd.canonicalize().ok().filter(|cwd| cwd.is_dir())?;
        let (argv, owner) = match record.source {
            Source::Report {
                mut command,
                owner_executable,
            } => {
                let rule = self.trust.values().find(|rule| {
                    let owner_matches = match (&rule.owner_executable, &owner_executable) {
                        (None, None) => true,
                        (Some(path), Some(owner)) => {
                            Self::canonical_executable(path).as_ref() == Some(owner)
                        }
                        _ => false,
                    };
                    owner_matches && Self::trust_matches(rule, &command, &cwd)
                })?;
                let executable = Self::report_executable(rule, &command)?;
                command.truncate(rule.command.len());
                if rule.program_path.is_some() {
                    command[0] = executable.into_os_string().into_string().ok()?;
                }
                (command, owner_executable)
            }
            Source::Detection {
                rule,
                command,
                executable,
            } => {
                let rule = self.detect.get(&rule)?;
                if rule.command != command
                    || Self::executable(rule.command.first()?)? != executable
                    || !Self::allows_directory(&rule.directories, &cwd)
                {
                    return None;
                }
                let argv = rule.run.as_ref().unwrap_or(&rule.command);
                Self::executable(argv.first()?)?;
                (argv.clone(), None)
            }
        };
        Some(ResumeLaunch {
            argv,
            cwd,
            path: Self::launch_path(owner.as_deref())?,
        })
    }
}

impl Record {
    fn save(path: &Path, record: Option<&Self>) -> Result<(), String> {
        AtomicFile::save(
            path,
            &serde_json::to_string(&record).map_err(|error| error.to_string())?,
        )
    }

    async fn load(path: &Path) -> Option<Self> {
        let metadata = tokio::fs::symlink_metadata(path).await.ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.mode() & 0o077 != 0 || Some(metadata.uid()) != Session::resume_user() {
                return None;
            }
        }
        if !metadata.is_file() || metadata.len() > 64 * 1024 {
            return None;
        }
        serde_json::from_slice(&tokio::fs::read(path).await.ok()?).ok()
    }
}

impl SessionState {
    fn resume_path(&self, key: &str) -> Option<PathBuf> {
        (key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then(|| self.workspace_directory().join("resume").join(key))
    }

    pub(crate) async fn take_resume(&self, key: &str) -> Option<ResumeLaunch> {
        let path = self.resume_path(key)?;
        let record = Record::load(&path).await?;
        self.clear_resume(key).await;
        // Do not launch a record that could not be consumed.
        if !matches!(tokio::fs::symlink_metadata(&path).await, Err(error) if error.kind() == ErrorKind::NotFound)
        {
            return None;
        }
        let config = self.resume.clone();
        let launch = tokio::task::spawn_blocking(move || config.launch(record))
            .await
            .ok()?;
        if launch.is_some() {
            tracing::info!(panel = key, "Relaunching saved terminal program");
        } else {
            tracing::info!(
                panel = key,
                "Saved terminal program no longer matches an available resume rule"
            );
        }
        launch
    }

    pub(crate) async fn clear_resume(&self, key: &str) {
        if let Some(path) = self.resume_path(key)
            && let Err(error) = tokio::fs::remove_file(path).await
            && error.kind() != ErrorKind::NotFound
        {
            tracing::warn!(%error, "Could not clear terminal resume record");
        }
    }

    pub(crate) fn watch_resume(&self, terminal: Arc<Session>, key: String) {
        if !self.resume.enabled() {
            return;
        }
        let state = self.clone();
        let mut changes = terminal.resume_changes();
        tokio::spawn(async move {
            let mut observed = None;
            let mut report_changed = true;
            loop {
                {
                    let _creation = state.session_creation.lock().await;
                    if state.ensure_running().is_err()
                        || !state.sessions.lock().await.contains_key(&terminal.id)
                    {
                        return;
                    }
                    observed = state
                        .refresh_resume(&terminal, &key, observed, false, report_changed)
                        .await;
                    if !terminal.is_running() {
                        state.clear_resume(&key).await;
                        return;
                    }
                }
                report_changed = tokio::select! {
                    _ = changes.changed() => true,
                    _ = tokio::time::sleep(Duration::from_millis(250)) => false,
                };
            }
        });
    }

    async fn refresh_resume(
        &self,
        terminal: &Arc<Session>,
        key: &str,
        previous: Option<Record>,
        force: bool,
        report_changed: bool,
    ) -> Option<Record> {
        let path = self.resume_path(key)?;
        let terminal = terminal.clone();
        let config = self.resume.clone();
        tokio::task::spawn_blocking(move || {
            let current = config.capture(&terminal, report_changed);
            if current != previous || force {
                if current.is_some() || path.exists() {
                    if let Err(error) = Record::save(&path, current.as_ref()) {
                        tracing::warn!(%error, "Could not save terminal resume record");
                        return previous;
                    }
                    if current.is_some() {
                        tracing::info!(terminal = %terminal.id, shutdown = force, "Saved terminal resume record");
                    } else {
                        tracing::info!(terminal = %terminal.id, shutdown = force, "Cleared terminal resume record because no eligible program is active");
                    }
                }
            }
            current
        })
        .await
        .ok()
        .flatten()
    }
}

impl ServerState {
    pub(crate) async fn snapshot_resume(&self) {
        if !self.resume.enabled() {
            return;
        }
        let ids: Vec<_> = self
            .workspace_sessions
            .lock()
            .await
            .keys()
            .cloned()
            .collect();
        for id in ids {
            let Ok(state) = self.session_state(&id).await else {
                continue;
            };
            let terminals: Vec<_> = state.sessions.lock().await.values().cloned().collect();
            for terminal in terminals {
                let key = state.layout.lock().await.panel_key(&terminal.id);
                state
                    .refresh_resume(&terminal, &key, None, true, false)
                    .await;
            }
        }
    }
}
