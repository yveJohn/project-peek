use super::Binding;
use std::{io, mem::MaybeUninit};
use tokio::process::{Child, Command};

pub struct Group {
    id: i32,
    born: u64,
}

fn info(pid: u32) -> Option<libc::proc_bsdinfo> {
    let mut data = MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let len = size_of::<libc::proc_bsdinfo>() as i32;
    // libproc writes a fixed-size proc_bsdinfo for this flavor. It is only
    // initialized if the kernel reported the complete record.
    let bytes = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            data.as_mut_ptr().cast(),
            len,
        )
    };
    if bytes != len {
        return None;
    }
    let value = unsafe { data.assume_init() };
    (value.pbi_uid == unsafe { libc::geteuid() }).then_some(value)
}
fn birth(info: &libc::proc_bsdinfo) -> u64 {
    info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec
}

impl Group {
    pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        let mut child = command.process_group(0).kill_on_drop(true).spawn()?;
        let pid = child
            .id()
            .ok_or_else(|| io::Error::other("启动后立即退出"))?;
        let Some(leader) = info(pid) else {
            let _ = child.start_kill();
            return Err(io::Error::other("无法核实进程身份"));
        };
        if leader.pbi_pgid != pid || pid <= 1 {
            let _ = child.start_kill();
            return Err(io::Error::other("未建立进程组"));
        }
        Ok((
            child,
            Self {
                id: pid as i32,
                born: birth(&leader),
            },
        ))
    }
    fn valid(&self) -> bool {
        // If the leader is gone, remaining members still own this process group.
        // A reused group leader has a different birth time; never signal it.
        info(self.id as u32).is_none_or(|v| birth(&v) == self.born && v.pbi_pgid == self.id as u32)
    }
    pub fn signal(&self, force: bool) {
        if self.valid() {
            unsafe {
                libc::killpg(self.id, if force { libc::SIGKILL } else { libc::SIGTERM });
            }
        }
    }
    pub fn alive(&self) -> bool {
        self.valid() && unsafe { libc::killpg(self.id, 0) } == 0
    }
    pub async fn listeners(&self) -> Vec<Binding> {
        if !self.valid() {
            return vec![];
        }
        sockets("-g", self.id as u32).await
    }
}
pub async fn present(binding: &Binding) -> bool {
    if !info(binding.pid).is_some_and(|i| birth(&i) == binding.born) {
        return false;
    }
    sockets("-p", binding.pid).await.contains(binding)
}

async fn sockets(filter: &str, id: u32) -> Vec<Binding> {
    let output = Command::new("/usr/sbin/lsof")
        .args([
            "-nP",
            "-a",
            filter,
            &id.to_string(),
            "-sTCP:LISTEN",
            "-iTCP",
            "-Fptn",
        ])
        .kill_on_drop(true)
        .output()
        .await;
    let Ok(output) = output else { return vec![] };
    let mut endpoints = vec![];
    let mut process = None;
    let mut v6 = false;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(value) = line.strip_prefix('p') {
            process = value.parse().ok().and_then(info).filter(|p| {
                if filter == "-g" {
                    p.pbi_pgid == id
                } else {
                    p.pbi_pid == id
                }
            });
        } else if let Some(kind) = line.strip_prefix('t') {
            v6 = kind == "IPv6";
        } else if let Some(name) = line.strip_prefix('n')
            && let Some(ref p) = process
            && let Some((address, port)) = name.rsplit_once(':')
            && matches!(address, "*" | "127.0.0.1" | "[::1]" | "[::]" | "0.0.0.0")
            && let Ok(port) = port.parse()
        {
            endpoints.push(Binding {
                pid: p.pbi_pid,
                born: birth(p),
                port,
                v6: v6 || address == "[::1]",
            });
        }
    }
    endpoints
}
