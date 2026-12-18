#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
use windows as platform;

use crate::{App, logs};
use project_peek_core as core;
use project_peek_protocol::*;
use std::{collections::BTreeMap, env, net::TcpListener, process::Stdio, time::Duration};
use tokio::{
    process::{Child, Command},
    time::{sleep, timeout},
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Binding {
    pid: u32,
    born: u64,
    port: u16,
    v6: bool,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Endpoint {
    socket: Binding,
    pub url: String,
    status: Option<u16>,
}
impl Endpoint {
    async fn healthy(&self, http: &reqwest::Client) -> bool {
        if !core::local_url(&self.url) {
            return false;
        }
        if let Ok(response) = http.get(&self.url).send().await {
            let code = response.status();
            return self.status.map_or_else(
                || code.is_success() || code.is_redirection(),
                |status| code.as_u16() == status,
            );
        }
        false
    }
    pub async fn valid(&self, http: &reqwest::Client) -> bool {
        platform::present(&self.socket).await
            && self.healthy(http).await
            && platform::present(&self.socket).await
    }
    pub async fn listening(&self) -> bool {
        platform::present(&self.socket).await
    }
}

fn port_conflict(service: &str, port: u16) -> Fault {
    let mut fault = Fault::new(
        "PORT_IN_USE",
        format!("{service} 的端口 {port} 已被占用"),
        "请在启动方案中更改端口及程序参数，或自行停止占用程序",
    );
    fault.service = Some(service.to_owned());
    fault
}
pub fn preflight(services: &[PlanStep]) -> Result<()> {
    let mut ports = std::collections::HashSet::new();
    for s in services {
        if let Readiness::Http {
            port: Some(port), ..
        } = s.ready
        {
            if !ports.insert(port) {
                return Err(port_conflict(&s.name, port));
            }
            for host in ["127.0.0.1", "::1"] {
                if TcpListener::bind((host, port))
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::AddrInUse)
                {
                    return Err(port_conflict(&s.name, port));
                }
            }
        }
    }
    Ok(())
}
pub fn missing(deps: &[String]) -> Fault {
    Fault::new(
        "DEPENDENCY_MISSING",
        format!("缺少 {}", deps.join("、")),
        "请自行准备依赖，或在启动方案里指定程序的绝对路径",
    )
}

fn variables(step: &PlanStep) -> Result<BTreeMap<String, String>> {
    let mut vars = BTreeMap::new();
    for (name, reference) in &step.env {
        let raw = if let Some(key) = reference.strip_prefix("env:") {
            env::var(key).ok()
        } else if let Some(key) = reference.strip_prefix("keychain:") {
            keyring::Entry::new("Project Peek", key)
                .ok()
                .and_then(|e| e.get_password().ok())
        } else {
            None
        };
        vars.insert(
            name.clone(),
            raw.filter(|v| !v.contains('\0'))
                .ok_or_else(|| missing(std::slice::from_ref(name)))?,
        );
    }
    Ok(vars)
}

fn build(spec: &CommandSpec, step: &PlanStep, vars: &BTreeMap<String, String>) -> Result<Command> {
    if !std::path::Path::new(&spec.program).is_absolute() {
        return Err(missing(std::slice::from_ref(&spec.program)));
    }
    // std::process::Command handles .cmd/.bat launchers. Restrict shell expansion
    // characters even for explicitly approved batch commands.
    #[cfg(windows)]
    {
        let lower = spec.program.to_ascii_lowercase();
        if (lower.ends_with(".cmd") || lower.ends_with(".bat"))
            && std::iter::once(&spec.program)
                .chain(&spec.args)
                .any(|s| s.contains(['%', '!', '\r', '\n', '"', '^', '&', '|', '<', '>']))
        {
            return Err(Fault::invalid(
                "批处理启动器不接受特殊字符，请改用可执行程序及参数数组",
            ));
        }
    }
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args).current_dir(&step.cwd).env_clear();
    for key in [
        "HOME",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "LANG",
        "LC_ALL",
        "SHELL",
        "SystemRoot",
        "ComSpec",
        "PATHEXT",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "PROGRAMFILES",
        "PROGRAMDATA",
        "HOMEDRIVE",
        "HOMEPATH",
        "USERNAME",
    ] {
        if let Some(v) = env::var_os(key) {
            cmd.env(key, v);
        }
    }
    cmd.env("PATH", core::runtime_path())
        .env("BROWSER", "none")
        .envs(vars)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    Ok(cmd)
}

pub struct Managed {
    pub step: PlanStep,
    child: Child,
    group: platform::Group,
    vars: BTreeMap<String, String>,
    pub endpoint: Option<Endpoint>,
    tx: tokio::sync::mpsc::Sender<String>,
}

impl Managed {
    pub async fn launch(app: &App, run: &Run, step: PlanStep) -> Result<Self> {
        let copy = step.clone();
        let vars = tokio::task::spawn_blocking(move || variables(&copy))
            .await
            .map_err(crate::store::storage)??;
        let tx = app
            .logs
            .stream(run, &step.name, core::Redactor::new(vars.values().cloned()))?;
        let mut command = build(&step.command, &step, &vars)?;
        let (mut child, group) = platform::Group::spawn(&mut command).map_err(|e| {
            Fault::new(
                if e.kind() == std::io::ErrorKind::NotFound {
                    "DEPENDENCY_MISSING"
                } else {
                    "PROCESS_EXITED"
                },
                format!("{} 未启动 · {e}", step.name),
                "检查可执行文件、工作目录和运行时权限",
            )
        })?;
        if let Some(stdout) = child.stdout.take() {
            tokio::spawn(logs::capture(stdout, tx.clone()));
        }
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(logs::capture(stderr, tx.clone()));
        }
        Ok(Self {
            child,
            group,
            step,
            vars,
            endpoint: None,
            tx,
        })
    }

    pub fn exited(&mut self) -> Option<Fault> {
        match self.child.try_wait() {
            Ok(None) => None,
            status => {
                let mut detail = status
                    .ok()
                    .flatten()
                    .map_or_else(|| "退出状态未知".to_owned(), |s| s.to_string());
                if let Readiness::Http {
                    port: Some(port), ..
                } = self.step.ready
                    && preflight(std::slice::from_ref(&self.step)).is_err()
                {
                    detail.push_str(&format!("，请检查端口 {port}"))
                }
                Some(Fault::new(
                    "PROCESS_EXITED",
                    format!("{} 已退出 · {detail}", self.step.name),
                    "查看该服务最后的日志，检查参数和依赖后重试",
                ))
            }
        }
    }

    pub async fn readiness(&mut self, http: &reqwest::Client) -> Result<()> {
        if matches!(self.step.ready, Readiness::Alive) {
            sleep(Duration::from_millis(550)).await;
            return self.exited().map_or(Ok(()), Err);
        }
        loop {
            if let Some(e) = self.exited() {
                return Err(e);
            }
            let Readiness::Http {
                port,
                path,
                status,
                https,
            } = &self.step.ready
            else {
                unreachable!()
            };
            // Discover listeners from the OS, never by trusting project output.
            for socket in self.group.listeners().await {
                if port.is_some_and(|expected| socket.port != expected) {
                    continue;
                }
                let scheme = if *https { "https" } else { "http" };
                let host = if socket.v6 { "[::1]" } else { "127.0.0.1" };
                let url = format!("{scheme}://{host}:{}{path}", socket.port);
                let endpoint = Endpoint {
                    socket,
                    url,
                    status: *status,
                };
                if endpoint.healthy(http).await && endpoint.listening().await {
                    self.endpoint = Some(endpoint);
                    return Ok(());
                }
            }
            sleep(Duration::from_millis(180)).await;
        }
    }
    pub async fn stop(&mut self, allow_hook: bool) {
        if allow_hook
            && let Some(spec) = &self.step.stop
            && let Ok(mut command) = build(spec, &self.step, &self.vars)
            && let Ok((mut hook, group)) = platform::Group::spawn(&mut command)
        {
            if let Some(pipe) = hook.stdout.take() {
                tokio::spawn(logs::capture(pipe, self.tx.clone()));
            }
            if let Some(pipe) = hook.stderr.take() {
                tokio::spawn(logs::capture(pipe, self.tx.clone()));
            }
            if timeout(Duration::from_secs(4), hook.wait()).await.is_err() {
                group.signal(true);
                let _ = hook.wait().await;
            }
        }
        self.group.signal(false);
        let _ = timeout(Duration::from_millis(1800), async {
            loop {
                let done = self.child.try_wait().is_ok_and(|s| s.is_some());
                if done && !self.group.alive() {
                    break;
                }
                sleep(Duration::from_millis(45)).await;
            }
        })
        .await;
        if self.group.alive() {
            self.group.signal(true);
        }
        let _ = timeout(Duration::from_secs(2), self.child.wait()).await;
    }
}
