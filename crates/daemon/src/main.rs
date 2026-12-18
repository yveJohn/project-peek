#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod access;
mod logs;
mod process;
mod runner;
mod scan;
mod store;

use project_peek_core as core;
use project_peek_protocol::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use store::{Store, storage};
use tokio::{
    sync::{Notify, watch},
    time::timeout,
};
use tokio_util::sync::CancellationToken;

pub struct App {
    home: PathBuf,
    admin: String,
    state: Mutex<Store>,
    events: watch::Sender<u64>,
    watch_roots: Notify,
    shutdown: CancellationToken,
    http: reqwest::Client,
    logs: logs::Logs,
}

impl App {
    fn store(&self) -> MutexGuard<'_, Store> {
        self.state.lock().expect("project database")
    }
    fn changed(&self) {
        self.events.send_modify(|n| *n = n.wrapping_add(1));
    }

    async fn request(self: &Arc<Self>, envelope: Envelope) -> Result<Value> {
        if let Request::Mcp { call } = envelope.request {
            return self.adapter(&envelope.credential, call).await;
        }
        if self.admin != envelope.credential {
            return Err(Fault::denied());
        }
        let audit = self.desktop_audit(&envelope.request);
        let refresh = matches!(
            envelope.request,
            Request::Cover { .. } | Request::Edit { .. } | Request::RemoveRoot { .. }
        );
        let response = self.desktop(envelope.request).await;
        if let Some((mut project, action)) = audit {
            if let Ok(value) = &response
                && let Some(id) = value["project_id"].as_str()
            {
                project = id.to_owned();
            }
            let result = response
                .as_ref()
                .map_or_else(|e| e.code.clone(), |_| "OK".to_owned());
            self.store().audit(Audit {
                at: now(),
                source: "桌面".into(),
                project,
                action,
                result,
            })?;
            self.changed();
        } else if refresh && response.is_ok() {
            self.changed();
        }
        response
    }

    // Persist a compact permission and lifecycle trail, never request bodies,
    // paths, environment variables, or text typed in the editor.
    fn desktop_audit(&self, request: &Request) -> Option<(String, String)> {
        use Request::*;
        let run_project = |id: &str| {
            self.store()
                .run(id)
                .map(|r| r.project_id)
                .unwrap_or_default()
        };
        let (target, action) = match request {
            Add { .. } => (String::new(), "添加项目"),
            Relocate { project_id, .. } => (project_id.clone(), "重新定位"),
            SaveProfiles { project_id, .. } => (project_id.clone(), "保存启动方案"),
            Approve { project_id, .. } => (project_id.clone(), "信任方案"),
            Untrust { project_id, .. } => (project_id.clone(), "撤销信任"),
            Start {
                project_id, once, ..
            } => (
                project_id.clone(),
                if once.is_some() {
                    "仅运行一次"
                } else {
                    "启动"
                },
            ),
            Stop { run_id } => (run_project(run_id), "停止"),
            Visit { run_id } => (run_project(run_id), "访问"),
            ClearLogs { run_id, .. } => (run_project(run_id), "清空日志"),
            EnableMcp { enabled } => (
                String::new(),
                if *enabled { "开启 MCP" } else { "关闭 MCP" },
            ),
            Grant { .. } => (String::new(), "创建接入"),
            Revoke { .. } => (String::new(), "撤销接入"),
            Edit { project_id, patch } if patch.ignored.is_some() => (
                project_id.clone(),
                if patch.ignored == Some(true) {
                    "移出列表"
                } else {
                    "恢复项目"
                },
            ),
            _ => return None,
        };
        Some((target, action.into()))
    }

    async fn desktop(self: &Arc<Self>, request: Request) -> Result<Value> {
        use Request::*;
        let response = match request {
            Ping => return Ok(json!({"version":VERSION})),
            Changes { after } => {
                let mut rx = self.events.subscribe();
                if *rx.borrow_and_update() == after {
                    let _ = timeout(Duration::from_secs(12), rx.changed()).await;
                }
                return Ok(json!(*rx.borrow_and_update()));
            }
            Snapshot => {
                let rev = *self.events.borrow();
                let mut snapshot = self.store().snapshot()?;
                snapshot.revision = rev;
                for name in [
                    "node", "npm", "pnpm", "yarn", "bun", "go", "cargo", "python3", "python",
                    "php", "composer", "docker", "code",
                ] {
                    snapshot
                        .runtimes
                        .insert(name.into(), core::resolve(name, &self.home, &self.home));
                }
                return Ok(json!(snapshot));
            }
            Scan { roots } => {
                self.scan(roots)?;
                Value::Null
            }
            RemoveRoot { path } => {
                self.remove_root(&path)?;
                Value::Null
            }
            Add { path } => {
                let p = core::inspect_project(&path)?;
                if p.path.starts_with(&self.home) {
                    return Err(Fault::outside());
                }
                let project = self.store().register(p, None, false)?;
                self.watch_roots.notify_one();
                json!(project)
            }
            Edit { project_id, patch } => {
                let membership = patch.ignored;
                let project = self.store().edit(&project_id, patch)?;
                if membership.is_some() && project.standalone {
                    self.watch_roots.notify_one();
                    if membership == Some(false) {
                        self.scan(vec![])?;
                    }
                }
                json!(project)
            }
            Cover { project_id, file } => {
                self.cover(&project_id, file).await?;
                Value::Null
            }
            Relocate { project_id, path } => {
                let p = core::inspect_project(&path)?;
                if p.path.starts_with(&self.home) {
                    return Err(Fault::outside());
                }
                let project = self.store().relocate(&project_id, p)?;
                self.watch_roots.notify_one();
                json!(project)
            }
            SaveProfiles {
                project_id,
                profiles,
            } => {
                let store = self.store();
                if store.active_for(&project_id)? {
                    return Err(Fault::invalid("请先停止运行，再修改启动配置"));
                }
                let mut p = store.project(&project_id)?;
                core::validate_profiles(&p.path, &profiles)?;
                if p.profiles != profiles {
                    store.clear_trust(&project_id)?;
                }
                p.manual_profiles = true;
                p.profiles = profiles;
                store.save_project(&p)?;
                json!(p)
            }
            Review {
                project_id,
                profile,
            } => return Ok(json!(self.review(&project_id, &profile).await?)),
            Approve {
                project_id,
                profile,
                fingerprint,
            } => {
                let current = self.review(&project_id, &profile).await?;
                if current.fingerprint != fingerprint {
                    return Err(Fault::approval());
                }
                self.store().allow(&project_id, &profile, &fingerprint)?;
                Value::Null
            }
            Untrust {
                project_id,
                profile,
            } => {
                self.store().untrust(&project_id, &profile)?;
                Value::Null
            }
            Start {
                project_id,
                profile,
                once,
            } => json!(self.start(&project_id, &profile, once, None).await?),
            Stop { run_id } => json!(self.stop(&run_id).await?),
            Visit { run_id } => json!(self.visit(&run_id).await?),
            Logs {
                run_id,
                service,
                lines,
            } => {
                let run = self.store().run(&run_id)?;
                return Ok(json!(self.read_logs(run, service, lines.min(2000)).await?));
            }
            ClearLogs { run_id, service } => {
                let run = self.store().run(&run_id)?;
                self.logs.clear(&run, &service)?;
                Value::Null
            }
            EnableMcp { enabled } => {
                self.store().set("mcp", &enabled)?;
                Value::Null
            }
            Grant {
                name,
                roots,
                permissions,
            } => json!(self.issue(name, roots, permissions)?),
            Revoke { grant_id } => {
                self.revoke(&grant_id)?;
                Value::Null
            }
            Shutdown { stop_services } => {
                {
                    let mut store = self.store();
                    if !stop_services && !store.controls.is_empty() {
                        return Err(Fault::invalid("仍有托管服务，已取消退出后台"));
                    }
                    store.closing = true;
                    for token in store.controls.values() {
                        token.cancel();
                    }
                }
                self.shutdown.cancel();
                Value::Null
            }
            Mcp { .. } => unreachable!(),
        };
        Ok(response)
    }
    async fn read_logs(&self, run: Run, service: String, count: usize) -> Result<Vec<String>> {
        let logs = self.logs.clone();
        tokio::task::spawn_blocking(move || logs.tail(&run, &service, count))
            .await
            .map_err(storage)?
    }
}

async fn serve(home: PathBuf) -> anyhow::Result<()> {
    private_dir(&home)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join("daemon.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Ok(()),
        Err(fs::TryLockError::Error(e)) => return Err(e.into()),
    }
    private_dir(&home.join("access"))?;
    let admin = format!("{}{}", id("desktop"), id("key"));
    let path = home.join("desktop.key");
    if path.exists() {
        fs::remove_file(&path)?;
    }
    write_private(&path, admin.as_bytes())?;
    let store = Store::open(&home)?;
    let logs = logs::Logs::new(home.join("logs"))?;
    let mut listener = Listener::bind(&home)?;
    let revision = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_micros() as u64;
    let app = Arc::new(App {
        home,
        admin,
        logs,
        state: Mutex::new(store),
        events: watch::channel(revision).0,
        watch_roots: Notify::new(),
        shutdown: CancellationToken::new(),
        http: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_millis(850))
            .build()?,
    });
    app.recover().await?;
    app.watch();
    let has_sources = {
        let store = app.store();
        !store.roots()?.is_empty() || !store.standalone_paths()?.is_empty()
    };
    if has_sources {
        app.scan(vec![])?
    }
    let semaphore = Arc::new(tokio::sync::Semaphore::new(64));
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            _=app.shutdown.cancelled()=>break,
            _=tokio::signal::ctrl_c()=>break,
            Some(_)=tasks.join_next(),if !tasks.is_empty()=>{},
            result=listener.accept()=>{
                let mut stream=match result{Ok(s)=>s,Err(e)=>{eprintln!("accept: {e}");continue}};
                let Ok(permit)=semaphore.clone().try_acquire_owned()else{continue};
                let server=app.clone();
                tasks.spawn(async move{
                    let _permit=permit;
                    if let Ok(Ok(envelope))=timeout(Duration::from_secs(5),receive(&mut stream)).await{
                        let result=server.request(envelope).await;
                        let _=timeout(Duration::from_secs(5),reply(&mut stream,result)).await;
                    }
                });
            }
        }
    }
    {
        let mut store = app.store();
        store.closing = true;
        for token in store.controls.values() {
            token.cancel();
        }
    }
    app.shutdown.cancel();
    app.changed();
    let mut events = app.events.subscribe();
    while !app.store().controls.is_empty() {
        events.changed().await?;
    }
    let _ = timeout(Duration::from_secs(2), async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
    drop(listener);
    drop(lock);
    Ok(())
}

#[tokio::main(worker_threads = 4)]
async fn main() -> anyhow::Result<()> {
    let home = data_dir()?;
    if let Err(e) = serve(home.clone()).await {
        if let Ok(mut log) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(home.join("daemon.log"))
        {
            let _ = writeln!(log, "{} {e}", now());
        }
        return Err(e);
    }
    Ok(())
}
