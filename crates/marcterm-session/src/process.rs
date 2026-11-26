use std::path::PathBuf;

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

impl Session {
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
