use clash_verge_logging::{Type, logging};
use std::{
    collections::{HashMap, VecDeque},
    ffi::{OsStr, OsString},
    io,
    os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, FILETIME},
    Storage::Packaging::Appx::{GetPackageFamilyName, PACKAGE_FAMILY_NAME_MAX_LENGTH},
    System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess,
    },
};

const CLAUDE_PACKAGE_FAMILY: &str = "Claude_pzs8sxrjxfjjc";

pub(super) struct ClaudeProcesses {
    system: System,
    tracked: HashMap<Pid, u64>,
}

struct ProcessIdentity {
    parent: Option<Pid>,
    started: u64,
    claude: bool,
}

fn is_claude(name: &OsStr, args: &[OsString]) -> bool {
    let name = name.as_encoded_bytes();
    if [b"claude.exe".as_slice(), b"claude-code.exe", b"claude helper.exe"]
        .iter()
        .any(|exe| name.eq_ignore_ascii_case(exe))
    {
        return true;
    }
    if !name.eq_ignore_ascii_case(b"node.exe") {
        return false;
    }
    args.iter()
        .skip(1)
        .map(|arg| arg.to_string_lossy())
        .find(|arg| !arg.starts_with('-'))
        .is_some_and(|script| {
            script
                .replace('/', "\\")
                .to_ascii_lowercase()
                .ends_with("\\@anthropic-ai\\claude-code\\cli.js")
        })
}

fn is_claude_broker(pid: Pid, name: &OsStr) -> bool {
    if !name.as_encoded_bytes().eq_ignore_ascii_case(b"RuntimeBroker.exe") {
        return false;
    }
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid.as_u32()) };
    if raw.is_null() {
        return false;
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut family = [0; PACKAGE_FAMILY_NAME_MAX_LENGTH as usize + 1];
    let mut len = family.len() as u32;
    let status = unsafe { GetPackageFamilyName(handle.as_raw_handle(), &mut len, family.as_mut_ptr()) };
    status == ERROR_SUCCESS
        && String::from_utf16_lossy(&family[..len.saturating_sub(1) as usize])
            .eq_ignore_ascii_case(CLAUDE_PACKAGE_FAMILY)
}

fn claude_tree(processes: &HashMap<Pid, ProcessIdentity>, tracked: &HashMap<Pid, u64>) -> HashMap<Pid, u64> {
    let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
    let mut pending = VecDeque::new();
    for (&pid, process) in processes {
        if process.started == 0 {
            continue;
        }
        if process.claude || tracked.get(&pid) == Some(&process.started) {
            pending.push_back(pid);
        }
        if let Some(parent) = process.parent
            && processes
                .get(&parent)
                .is_some_and(|entry| entry.started <= process.started)
        {
            children.entry(parent).or_default().push(pid);
        }
    }

    let mut targets = HashMap::new();
    while let Some(pid) = pending.pop_front() {
        if targets.insert(pid, processes[&pid].started).is_none()
            && let Some(children) = children.get(&pid)
        {
            pending.extend(children.iter().copied());
        }
    }
    targets
}

impl ClaudeProcesses {
    pub(super) fn new() -> Result<Self, sysinfo::Error> {
        Ok(Self {
            system: System::new()?,
            tracked: HashMap::new(),
        })
    }

    pub(super) fn update(&mut self, stop: bool, is_current: impl Fn() -> bool) {
        if !is_current() {
            return;
        }
        let refresh = ProcessRefreshKind::nothing().without_tasks();
        self.system
            .refresh_processes_specifics(ProcessesToUpdate::All, true, refresh);
        let node_processes: Vec<_> = self
            .system
            .processes()
            .values()
            .filter(|process| process.name().as_encoded_bytes().eq_ignore_ascii_case(b"node.exe"))
            .map(sysinfo::Process::pid)
            .collect();
        if !node_processes.is_empty() {
            self.system.refresh_processes_specifics(
                ProcessesToUpdate::Some(&node_processes),
                true,
                refresh.with_cmd(UpdateKind::OnlyIfNotSet),
            );
        }

        let processes = self
            .system
            .processes()
            .iter()
            .map(|(&pid, process)| {
                (
                    pid,
                    ProcessIdentity {
                        parent: process.parent(),
                        started: process.start_time(),
                        claude: is_claude(process.name(), process.cmd()) || is_claude_broker(pid, process.name()),
                    },
                )
            })
            .collect();
        self.tracked = claude_tree(&processes, &self.tracked);

        if stop {
            for (&pid, &started) in &self.tracked {
                if !is_current() {
                    break;
                }
                if let Err(error) = terminate(pid, started) {
                    logging!(debug, Type::Core, "Could not end Claude process {pid}: {error}");
                }
            }
            if is_current()
                && let Err(error) = cowork::stop()
            {
                logging!(warn, Type::Core, "Could not stop the Claude Cowork service: {error}");
            }
        }
    }
}

fn terminate(pid: Pid, started: u64) -> io::Result<()> {
    let raw = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid.as_u32()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe { GetProcessTimes(handle.as_raw_handle(), &mut creation, &mut exit, &mut kernel, &mut user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let created = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
    // A recycled PID must not authorize terminating the new process.
    let started_at = (created / 10_000_000).saturating_sub(11_644_473_600);
    if started == started_at && unsafe { TerminateProcess(handle.as_raw_handle(), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{ProcessIdentity, claude_tree, is_claude, terminate};
    use std::{
        collections::HashMap,
        ffi::{OsStr, OsString},
        process::{Command, Stdio},
    };
    use sysinfo::{Pid, ProcessesToUpdate, System};

    #[test]
    fn recognizes_only_the_claude_node_entry_point() {
        let node = OsStr::new("node.exe");
        let script = OsString::from(r"D:\tools\node_modules\@anthropic-ai\claude-code\cli.js");
        assert!(is_claude(OsStr::new("Claude.exe"), &[]));
        assert!(is_claude(node, &[node.to_owned(), script.clone()]));
        assert!(!is_claude(node, &[node.to_owned(), "other.js".into(), script]));
    }

    #[test]
    fn keeps_claude_descendants_and_rejects_reused_ancestor_pids() {
        let pid = Pid::from_u32;
        let mut processes = HashMap::from([
            (
                pid(1),
                ProcessIdentity {
                    parent: None,
                    started: 10,
                    claude: true,
                },
            ),
            (
                pid(2),
                ProcessIdentity {
                    parent: Some(pid(1)),
                    started: 11,
                    claude: false,
                },
            ),
            (
                pid(3),
                ProcessIdentity {
                    parent: Some(pid(2)),
                    started: 12,
                    claude: false,
                },
            ),
            (
                pid(4),
                ProcessIdentity {
                    parent: Some(pid(1)),
                    started: 9,
                    claude: false,
                },
            ),
        ]);
        let known = claude_tree(&processes, &HashMap::new());
        assert_eq!(known, HashMap::from([(pid(1), 10), (pid(2), 11), (pid(3), 12)]));
        let _ = processes.remove(&pid(1));
        assert_eq!(
            claude_tree(&processes, &known),
            HashMap::from([(pid(2), 11), (pid(3), 12)])
        );
    }

    #[test]
    fn terminates_only_the_matching_process_instance() -> anyhow::Result<()> {
        let mut child = Command::new("ping.exe")
            .args(["-n", "10", "127.0.0.1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let pid = Pid::from_u32(child.id());
        let mut system = System::new()?;
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        let started = system
            .process(pid)
            .ok_or_else(|| anyhow::anyhow!("test process was not found"))?
            .start_time();

        terminate(pid, started + 1)?;
        assert!(child.try_wait()?.is_none());
        terminate(pid, started)?;
        assert_eq!(child.wait()?.code(), Some(1));
        Ok(())
    }
}
mod cowork;
