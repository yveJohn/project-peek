//! Suspend the launcher until it belongs to a kill-on-close Job. This also
//! covers descendants created immediately by npm.cmd and other shims.
use super::Binding;
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
};
use tokio::process::{Child, Command};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, INVALID_HANDLE_VALUE},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
        TCP_TABLE_OWNER_PID_LISTENER,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
    System::{
        Console::{AttachConsole, CTRL_BREAK_EVENT, FreeConsole, GenerateConsoleCtrlEvent},
        Diagnostics::ToolHelp::*,
        JobObjects::*,
        Threading::*,
    },
};

fn owned(raw: HANDLE) -> io::Result<OwnedHandle> {
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // Callers pass handles freshly created by Win32, transferring ownership once.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

pub struct Group {
    job: OwnedHandle,
    pid: u32,
}

impl Group {
    pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        unsafe {
            let job = owned(CreateJobObjectW(null_mut(), std::ptr::null()))?;
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of_val(&limits) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let mut child = command
                .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_SUSPENDED | CREATE_NO_WINDOW)
                .kill_on_drop(true)
                .spawn()?;
            let pid = child.id().ok_or_else(|| io::Error::other("子进程已退出"))?;
            let handle = child
                .raw_handle()
                .ok_or_else(|| io::Error::other("无法取得进程句柄"))?;
            if AssignProcessToJobObject(job.as_raw_handle(), handle) == 0 {
                let err = io::Error::last_os_error();
                let _ = child.start_kill();
                return Err(err);
            }
            let threads = owned(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0))?;
            let mut entry = THREADENTRY32 {
                dwSize: size_of::<THREADENTRY32>() as u32,
                ..Default::default()
            };
            let mut ok = Thread32First(threads.as_raw_handle(), &mut entry);
            while ok != 0 {
                if entry.th32OwnerProcessID == pid {
                    let thread = owned(OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID))?;
                    if ResumeThread(thread.as_raw_handle()) == u32::MAX {
                        return Err(io::Error::last_os_error());
                    }
                    return Ok((child, Self { job, pid }));
                }
                ok = Thread32Next(threads.as_raw_handle(), &mut entry);
            }
            Err(io::Error::other("无法恢复服务启动线程"))
        }
    }
    pub fn signal(&self, force: bool) {
        // Console attachment is process-wide. Never detach the caller's console
        // or target group 0. A GUI process may have no console; inactivity then
        // falls through to the normal timeout and owned-job cleanup.
        static CONSOLE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        unsafe {
            if force {
                TerminateJobObject(self.job.as_raw_handle(), 1);
                return;
            }
            let Ok(_lock) = CONSOLE.lock() else {
                return;
            };
            if self.pid != 0
                && belongs(self.pid, Some(self.job.as_raw_handle())).is_some()
                && AttachConsole(self.pid) != 0
            {
                if belongs(self.pid, Some(self.job.as_raw_handle())).is_some() {
                    GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, self.pid);
                }
                FreeConsole();
            }
        }
    }
    pub fn alive(&self) -> bool {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of_val(&info) as u32,
                null_mut(),
            ) != 0
                && info.ActiveProcesses > 0
        }
    }
    pub async fn listeners(&self) -> Vec<Binding> {
        sockets(|pid| belongs(pid, Some(self.job.as_raw_handle())))
    }
}
pub async fn present(binding: &Binding) -> bool {
    sockets(|pid| {
        if pid == binding.pid {
            belongs(pid, None)
        } else {
            None
        }
    })
    .contains(binding)
}

fn belongs(pid: u32, job: Option<HANDLE>) -> Option<u64> {
    unsafe {
        let process = owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)).ok()?;
        let mut member = 0;
        if let Some(job) = job
            && (IsProcessInJob(process.as_raw_handle(), job, &mut member) == 0 || member == 0)
        {
            return None;
        }
        let mut born = FILETIME::default();
        if GetProcessTimes(
            process.as_raw_handle(),
            &mut born,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        ) == 0
        {
            return None;
        }
        Some((born.dwHighDateTime as u64) << 32 | born.dwLowDateTime as u64)
    }
}

fn sockets(check: impl Fn(u32) -> Option<u64>) -> Vec<Binding> {
    let mut endpoints = vec![];
    for (family, v6) in [(AF_INET, false), (AF_INET6, true)] {
        let mut bytes = 0;
        unsafe {
            if GetExtendedTcpTable(
                null_mut(),
                &mut bytes,
                0,
                family as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            ) != ERROR_INSUFFICIENT_BUFFER
            {
                continue;
            }
            let mut data = vec![0u32; (bytes as usize).div_ceil(4)];
            if GetExtendedTcpTable(
                data.as_mut_ptr().cast(),
                &mut bytes,
                0,
                family as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            ) != 0
            {
                continue;
            }
            // MIB_TCP{,6}TABLE_OWNER_PID = count followed by DWORD aligned rows.
            let rows = data.as_ptr().add(1);
            let stride = if v6 {
                size_of::<MIB_TCP6ROW_OWNER_PID>()
            } else {
                size_of::<MIB_TCPROW_OWNER_PID>()
            };
            if data[0] as usize * stride + 4 > data.len() * 4 {
                continue;
            }
            for i in 0..data[0] as usize {
                let (pid, port) = if v6 {
                    let row = &*rows.cast::<MIB_TCP6ROW_OWNER_PID>().add(i);
                    if ![std::net::Ipv6Addr::LOCALHOST.octets(), [0; 16]].contains(&row.ucLocalAddr)
                    {
                        continue;
                    }
                    (row.dwOwningPid, row.dwLocalPort)
                } else {
                    let row = &*rows.cast::<MIB_TCPROW_OWNER_PID>().add(i);
                    if ![[127, 0, 0, 1], [0; 4]].contains(&row.dwLocalAddr.to_ne_bytes()) {
                        continue;
                    }
                    (row.dwOwningPid, row.dwLocalPort)
                };
                if let Some(born) = check(pid) {
                    endpoints.push(Binding {
                        pid,
                        born,
                        port: u16::from_be(port as u16),
                        v6,
                    })
                }
            }
        }
    }
    endpoints
}
