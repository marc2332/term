use std::path::PathBuf;

#[cfg(target_os = "linux")]
use rustix::process::{Pid as KernelPid, getpgid, getsid};
use serde::Serialize;
#[cfg(unix)]
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::Session;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ForegroundProcess {
    pub pid: u32,
    pub name: String,
    pub executable: Option<PathBuf>,
    pub cwd: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResumeProcess {
    pub pid: u32,
    pub started: u64,
    pub executable: PathBuf,
    pub cwd: PathBuf,
    pub argv: Vec<std::ffi::OsString>,
}

impl Session {
    pub fn resume_user() -> Option<u32> {
        #[cfg(target_os = "linux")]
        {
            let uid = rustix::process::geteuid().as_raw();
            (uid != 0 && uid == rustix::process::getuid().as_raw()).then_some(uid)
        }
        #[cfg(not(target_os = "linux"))]
        None
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn resume_process(&self, owner: Option<u32>) -> Result<ResumeProcess, &'static str> {
        let root = self.root_pid.ok_or("PTY process is unavailable")?;
        let foreground = self.resume_foreground_group()?;
        let identifier = owner.unwrap_or(foreground.as_raw_pid() as u32);
        if identifier == root && self.root_is_shell {
            return Err("the owner is the interactive shell");
        }
        let kernel_pid = i32::try_from(identifier)
            .ok()
            .and_then(KernelPid::from_raw)
            .ok_or("invalid owner PID")?;
        if getsid(Some(kernel_pid)).map(|session| session.as_raw_pid() as u32) != Ok(root) {
            return Err("the owner is not in this PTY session");
        }
        if getpgid(Some(kernel_pid)) != Ok(foreground) {
            return Err("the owner is not in the foreground process group");
        }

        let pid = Pid::from_u32(identifier);
        let group_leader = Pid::from_u32(foreground.as_raw_pid() as u32);
        let mut system = System::new();
        let processes = [pid, group_leader];
        let count = if pid == group_leader { 1 } else { 2 };
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&processes[..count]),
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_exe(UpdateKind::Always)
                .with_cwd(UpdateKind::Always)
                .with_cmd(UpdateKind::Always)
                .with_user(UpdateKind::Always),
        );
        let process = system
            .process(pid)
            .ok_or("the owner exited or could not be inspected")?;
        let uid = Self::resume_user().ok_or("resume is disabled for this user")?;
        let same_user = |process: &sysinfo::Process| {
            process.user_id().map(|user| **user) == Some(uid)
                && process.effective_user_id().map(|user| **user) == Some(uid)
        };
        if !same_user(process) {
            return Err("the owner's user could not be verified");
        }
        if let Some(parent) = process.parent().filter(|_| identifier != root) {
            let is_direct_child = parent.as_u32() == root;
            let is_child_of_foreground_job = owner.is_some()
                && parent == group_leader
                && system.process(group_leader).is_some_and(|leader| {
                    leader
                        .parent()
                        .is_some_and(|parent| parent.as_u32() == root)
                        && same_user(leader)
                });
            if !is_direct_child && !is_child_of_foreground_job {
                return Err("the owner is not a direct child of the PTY or its foreground job");
            }
        } else if identifier != root {
            return Err("the owner's parent could not be verified");
        }
        if self.resume_foreground_group()? != foreground
            || getpgid(Some(kernel_pid)) != Ok(foreground)
        {
            return Err("the foreground process group changed");
        }
        Ok(ResumeProcess {
            pid: identifier,
            started: process.start_time(),
            executable: process
                .exe()
                .ok_or("the owner's executable could not be read")?
                .to_path_buf(),
            cwd: process
                .cwd()
                .ok_or("the owner's working directory could not be read")?
                .to_path_buf(),
            argv: process.cmd().to_vec(),
        })
    }

    #[cfg(target_os = "linux")]
    fn resume_foreground_group(&self) -> Result<KernelPid, &'static str> {
        self.master
            .lock()
            .map_err(|_| "PTY is unavailable")?
            .process_group_leader()
            .and_then(KernelPid::from_raw)
            .ok_or("the PTY has no foreground process group")
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn resume_process(
        &self,
        _owner: Option<u32>,
    ) -> Result<ResumeProcess, &'static str> {
        Err("resume is not supported on this platform")
    }

    #[cfg(unix)]
    pub fn foreground_process(&self) -> Result<Option<ForegroundProcess>, String> {
        let foreground = self
            .master
            .lock()
            .map_err(|_| "Terminal unavailable")?
            .process_group_leader();
        let Some(identifier) = foreground.and_then(|identifier| u32::try_from(identifier).ok())
        else {
            return Ok(None);
        };

        let pid = Pid::from_u32(identifier);
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_exe(UpdateKind::Always)
                .with_cwd(UpdateKind::Always),
        );
        let Some(process) = system.process(pid) else {
            return Ok(None);
        };
        let Some(cwd) = process.cwd() else {
            return Ok(None);
        };
        let current = self
            .master
            .lock()
            .map_err(|_| "Terminal unavailable")?
            .process_group_leader();
        if foreground != current {
            return Ok(None);
        }

        Ok(Some(ForegroundProcess {
            pid: identifier,
            name: process.name().to_string_lossy().into_owned(),
            executable: process.exe().map(PathBuf::from),
            cwd: cwd.to_path_buf(),
        }))
    }

    #[cfg(not(unix))]
    pub fn foreground_process(&self) -> Result<Option<ForegroundProcess>, String> {
        Ok(None)
    }
}
