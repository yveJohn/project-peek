use crate::{
    App,
    process::{self, Endpoint, Managed},
    store::{Store, storage},
};
use project_peek_core as core;
use project_peek_protocol::*;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    task::JoinSet,
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;

pub fn profile(p: &Project, name: &str) -> Result<Profile> {
    p.profiles
        .iter()
        .find(|v| v.name == name)
        .cloned()
        .ok_or_else(|| {
            Fault::new(
                "PROFILE_MISSING",
                "找不到所选启动方案",
                "在项目详情中编辑并确认启动方案",
            )
        })
}
fn can_start(store: &Store, p: &Project, grant: Option<&Grant>) -> Result<()> {
    if p.ignored {
        return Err(Fault::denied());
    }
    if let Some(grant) = grant {
        if !grant.permissions.control || !store.valid_grant(&grant.grant_id)? {
            return Err(Fault::denied());
        }
        if core::authorized(&grant.roots, &p.path)? != p.path {
            return Err(Fault::outside());
        }
    }
    Ok(())
}

impl App {
    pub async fn review(&self, id: &str, name: &str) -> Result<Review> {
        let project = self.store().project(id)?;
        let selected = profile(&project, name)?;
        let mut review = tokio::task::spawn_blocking(move || core::review(&project, &selected))
            .await
            .map_err(storage)??;
        review.approved = self.store().approved(id, name, &review.fingerprint)?;
        Ok(review)
    }

    pub async fn start(
        self: &Arc<Self>,
        id: &str,
        name: &str,
        once: Option<String>,
        grant: Option<Grant>,
    ) -> Result<Run> {
        let project = self.store().project(id)?;
        can_start(&self.store(), &project, grant.as_ref())?;
        let selected = profile(&project, name)?;
        let review = self.review(id, name).await?;
        let mut store = self.store();
        let current = store.project(id)?;
        can_start(&store, &current, grant.as_ref())?;
        if store.closing {
            return Err(Fault::transport("后台正在退出"));
        }
        let temporary = grant.is_none() && once.as_deref() == Some(&review.fingerprint);
        if (!temporary && !store.approved(id, name, &review.fingerprint)?)
            || current.path != project.path
            || profile(&current, name)? != selected
        {
            return Err(Fault::approval());
        }
        if let Some(mut run) = store.last_run(id, Some(name))?
            && (run.state.active() || run.state == State::External)
        {
            run.reused = true;
            return Ok(run);
        }
        if !review.missing.is_empty() {
            return Err(process::missing(&review.missing));
        }
        process::preflight(&review.services)?;
        let cancel = CancellationToken::new();
        let run = Run {
            run_id: id_for_run(),
            operation_id: project_peek_protocol::id("op"),
            project_id: id.into(),
            profile: name.into(),
            state: State::Starting,
            started_at: now(),
            services: review
                .services
                .iter()
                .map(|s| Instance {
                    name: s.name.clone(),
                    state: State::Waiting,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        store.save_run(&run)?;
        store.controls.insert(run.run_id.clone(), cancel.clone());
        drop(store);
        self.changed();
        let task = Supervisor {
            app: self.clone(),
            project,
            selected,
            review,
            grant,
            temporary,
            cancel,
            run: run.clone(),
            managed: HashMap::new(),
        };
        tokio::spawn(task.execute());
        Ok(run)
    }

    pub async fn stop(&self, id: &str) -> Result<Run> {
        let mut events = self.events.subscribe();
        {
            let store = self.store();
            let mut run = store.run(id)?;
            if run.state == State::External {
                return Err(Fault::new(
                    "PERMISSION_DENIED",
                    "外部服务不归本程序托管",
                    "请在启动它的程序中停止",
                ));
            }
            if let Some(cancel) = store.controls.get(id) {
                run.state = State::Stopping;
                run.url = None;
                store.save_run(&run)?;
                cancel.cancel();
            } else {
                if run.state != State::Stopped {
                    run.state = State::Stopped;
                    run.url = None;
                    for s in &mut run.services {
                        s.state = State::Stopped;
                        s.url = None;
                    }
                    store.save_run(&run)?;
                }
                return Ok(run);
            }
        }
        self.changed();
        let result = timeout(Duration::from_secs(24), async {
            loop {
                if !self.store().controls.contains_key(id) {
                    return self.store().run(id);
                }
                events.changed().await.map_err(storage)?;
            }
        })
        .await;
        result.unwrap_or_else(|_| self.store().run(id))
    }

    pub async fn visit(&self, id: &str) -> Result<String> {
        let (run, record) = {
            let store = self.store();
            (store.run(id)?, store.listener::<Endpoint>(id)?)
        };
        if !matches!(run.state, State::Ready | State::External) {
            return Err(Fault::invalid("项目尚未就绪"));
        }
        if let Some(record) = record
            && run.url.as_ref() == Some(&record.url)
            && record.valid(&self.http).await
        {
            let store = self.store();
            if !matches!(store.run(id)?.state, State::Ready | State::External) {
                return Err(Fault::invalid("项目已停止"));
            }
            let mut p = store.project(&run.project_id)?;
            p.last_opened = Some(now());
            store.save_project(&p)?;
            return Ok(record.url);
        }
        Err(Fault::new(
            "PROCESS_EXITED",
            "无法核实原有网页地址",
            "请在项目详情中检查服务和端口",
        ))
    }

    /// Do not restore ownership after the supervising process was lost. Only a
    /// previously verified, still-identical listener can become an external link.
    pub async fn recover(self: &Arc<Self>) -> Result<()> {
        let runs = self.store().runs()?;
        for mut run in runs
            .into_iter()
            .filter(|r| r.state.active() || r.state == State::External)
        {
            let record = self.store().listener::<Endpoint>(&run.run_id)?;
            let verified = if let Some(ep) = &record
                && run.url.as_ref() == Some(&ep.url)
            {
                ep.valid(&self.http).await
            } else {
                false
            };
            for s in &mut run.services {
                if verified && s.url == run.url {
                    s.state = State::External
                } else {
                    s.url = None;
                    s.state = State::Stopped
                }
            }
            if verified {
                run.state = State::External;
                self.store().save_run(&run)?;
                let app = self.clone();
                let endpoint = record.expect("verified listener");
                tokio::spawn(async move {
                    while endpoint.listening().await {
                        sleep(Duration::from_secs(3)).await
                    }
                    run.state = State::Stopped;
                    run.url = None;
                    for s in &mut run.services {
                        s.state = State::Stopped;
                        s.url = None;
                    }
                    let _ = app.store().save_run(&run);
                    app.changed();
                });
            } else {
                run.state = State::Failed;
                run.url = None;
                run.error = Some(Fault::new(
                    "PROCESS_EXITED",
                    "原后台异常退出，已解除托管",
                    "检查残留进程和端口后重试",
                ));
                self.store().save_run(&run)?;
            }
        }
        Ok(())
    }
}

fn id_for_run() -> String {
    id("r")
}

struct Supervisor {
    app: Arc<App>,
    project: Project,
    selected: Profile,
    review: Review,
    grant: Option<Grant>,
    temporary: bool,
    cancel: CancellationToken,
    run: Run,
    managed: HashMap<String, Managed>,
}

impl Supervisor {
    fn publish(&self) -> Result<()> {
        let store = self.app.store();
        if !self.cancel.is_cancelled() || !self.run.state.active() {
            store.save_run(&self.run)?;
            self.app.changed();
        }
        Ok(())
    }
    fn service(&mut self, name: &str) -> &mut Instance {
        self.run
            .services
            .iter_mut()
            .find(|s| s.name == name)
            .expect("validated service")
    }
    async fn recheck(&self) -> Result<()> {
        let current = self
            .app
            .review(&self.project.project_id, &self.selected.name)
            .await?;
        if current.fingerprint != self.review.fingerprint || !self.temporary && !current.approved {
            return Err(Fault::approval());
        }
        can_start(&self.app.store(), &self.project, self.grant.as_ref())
    }

    async fn run_all(&mut self) -> Result<()> {
        for level in core::layers(&self.selected)? {
            if self.cancel.is_cancelled() {
                return Ok(());
            }
            for index in &level {
                let name = self.selected.services[*index].name.clone();
                self.service(&name).state = State::Starting;
            }
            self.publish()?;
            self.recheck().await?;
            let mut tasks = JoinSet::new();
            let abort_level = self.cancel.child_token();
            for index in level {
                let svc = &self.selected.services[index];
                let step = self
                    .review
                    .services
                    .iter()
                    .find(|s| s.name == svc.name)
                    .unwrap()
                    .clone();
                let limit = Duration::from_secs(svc.timeout_secs);
                let cancel = abort_level.clone();
                let app = self.app.clone();
                let run = self.run.clone();
                tasks.spawn(async move{
                    let name=step.name.clone();
                    if cancel.is_cancelled(){return (name,None,Ok(()))}
                    match Managed::launch(&app,&run,step).await{
                        Err(e)=>(name,None,Err(e)),
                        Ok(mut task)=>{
                            let outcome=tokio::select!{
                                _=cancel.cancelled()=>Ok(()),
                                r=timeout(limit,task.readiness(&app.http))=>r.unwrap_or_else(|_|Err(Fault::new(
                                    "START_TIMEOUT",format!("{name} 在 {} 秒内未就绪",limit.as_secs()),"检查监听端口、HTTP 路径或调整超时"))),
                            };
                            (name,Some(task),outcome)
                        }
                    }
                });
            }
            let mut error = None;
            while let Some(result) = tasks.join_next().await {
                let (name, managed, outcome) = match result {
                    Ok(v) => v,
                    Err(e) => {
                        error = Some(storage(e));
                        abort_level.cancel();
                        continue;
                    }
                };
                if let Some(task) = managed {
                    self.service(&name).url = task.endpoint.as_ref().map(|e| e.url.clone());
                    self.managed.insert(name.clone(), task);
                }
                if let Err(e) = outcome {
                    let state = self.service(&name);
                    state.state = State::Failed;
                    state.error = Some(e.clone());
                    error.get_or_insert(e);
                    abort_level.cancel();
                } else if !abort_level.is_cancelled() {
                    self.service(&name).state = State::Ready;
                }
                self.publish()?;
            }
            if let Some(error) = error {
                return Err(error);
            }
            for task in self.managed.values_mut() {
                if let Some(error) = task.exited() {
                    return Err(error);
                }
            }
        }
        if self.cancel.is_cancelled() {
            return Ok(());
        }
        if let Some(name) = &self.selected.entry {
            let endpoint = self
                .managed
                .get(name)
                .and_then(|m| m.endpoint.as_ref())
                .ok_or_else(|| Fault::invalid("访问入口尚未就绪"))?;
            self.app.store().save_listener(&self.run.run_id, endpoint)?;
            self.run.url = Some(endpoint.url.clone());
        }
        self.run.state = State::Ready;
        self.publish()?;
        let mut tick = 0usize;
        loop {
            tokio::select! {
                _=self.cancel.cancelled()=>return Ok(()),
                _=sleep(Duration::from_millis(350))=>{}
            }
            tick += 1;
            let mut failures = vec![];
            for state in &self.run.services {
                if state.state != State::Ready {
                    continue;
                }
                let service = self.managed.get_mut(&state.name).unwrap();
                let mut e = service.exited();
                if tick.is_multiple_of(8)
                    && let Some(endpoint) = &service.endpoint
                    && !endpoint.listening().await
                {
                    e = Some(Fault::new(
                        "PROCESS_EXITED",
                        format!("{} 不再监听原端口", state.name),
                        "请检查服务日志后重启",
                    ))
                }
                if let Some(e) = e {
                    failures.push((state.name.clone(), e))
                }
            }
            if !failures.is_empty() {
                for (name, e) in failures {
                    let instance = self.service(&name);
                    instance.state = State::Failed;
                    instance.url = None;
                    instance.error = Some(e.clone());
                    self.run.error = Some(e);
                }
                self.run.url = None;
                if !self.run.services.iter().any(|s| s.state == State::Ready) {
                    return Err(self.run.error.clone().unwrap());
                }
                self.run.state = State::Partial;
                self.publish()?;
            }
        }
    }

    async fn execute(mut self) {
        let outcome = self.run_all().await;
        if let Err(e) = outcome {
            self.run.error = Some(e);
        }
        self.run.url = None;
        // Re-check before running an optional stop program; terminate the owned
        // tree even if the project was removed or its stop hook is no longer trusted.
        let allow_hook = self.recheck().await.is_ok();
        for layer in core::layers(&self.selected)
            .unwrap_or_default()
            .into_iter()
            .rev()
        {
            let mut stops = JoinSet::new();
            for index in layer {
                let name = &self.selected.services[index].name;
                if let Some(mut task) = self.managed.remove(name) {
                    stops.spawn(async move {
                        task.stop(allow_hook).await;
                    });
                }
            }
            while stops.join_next().await.is_some() {}
        }
        let failed = self.run.error.is_some() && !self.cancel.is_cancelled();
        self.run.state = if failed {
            State::Failed
        } else {
            State::Stopped
        };
        if !failed {
            self.run.error = None
        }
        for s in &mut self.run.services {
            if !(failed && s.state == State::Failed) {
                s.state = State::Stopped
            }
            s.url = None;
        }
        let mut store = self.app.store();
        if let Err(e) = store.save_run(&self.run) {
            eprintln!("{e}")
        }
        store.controls.remove(&self.run.run_id);
        self.app.changed();
    }
}
