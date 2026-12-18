use crate::{App, store::storage};
use project_peek_core as core;
use project_peek_protocol::*;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

impl App {
    pub fn issue(
        &self,
        name: String,
        roots: Vec<PathBuf>,
        permissions: Permissions,
    ) -> Result<Grant> {
        if name.trim().is_empty() || roots.is_empty() {
            return Err(Fault::invalid("请填写接入名称并选择至少一个授权目录"));
        }
        let mut roots = roots
            .iter()
            .map(|r| core::real_dir(r))
            .collect::<Result<Vec<_>>>()?;
        roots.sort();
        roots.dedup();
        if roots.iter().any(|r| r.starts_with(&self.home)) {
            return Err(Fault::outside());
        }
        let grant = Grant {
            grant_id: id("g"),
            name: name.trim().chars().take(64).collect(),
            roots,
            permissions,
        };
        let file = credential_file(&self.home, &grant.grant_id).map_err(storage)?;
        let secret = format!("{}{}", id("access"), id("key"));
        write_private(&file, secret.as_bytes()).map_err(storage)?;
        self.store().issue(&grant, &secret)?;
        Ok(grant)
    }
    pub fn revoke(&self, id: &str) -> Result<()> {
        let file = credential_file(&self.home, id).map_err(storage)?;
        self.store().revoke(id)?;
        if file.exists() {
            std::fs::remove_file(file).map_err(storage)?;
        }
        Ok(())
    }

    fn visible(&self, grant: &Grant, p: &Project) -> Result<()> {
        if p.ignored || p.missing || p.path.starts_with(&self.home) {
            return Err(Fault::outside());
        }
        if core::authorized(&grant.roots, &p.path)? != p.path {
            return Err(Fault::outside());
        }
        Ok(())
    }

    fn summary(&self, p: &Project) -> Value {
        let clean = core::Redactor::default();
        json!({"project_id":p.project_id,"name":clean.line(&p.name),"path":p.path,
            "summary":clean.line(p.summary()),"stacks":p.stacks,"archived":p.archived})
    }
    async fn describe(&self, p: &Project) -> Result<Value> {
        let mut value = self.summary(p);
        let mut profiles = vec![];
        for profile in &p.profiles {
            let reviewed = self.review(&p.project_id, &profile.name).await;
            let approved = reviewed.as_ref().is_ok_and(|review| review.approved);
            let missing = match reviewed {
                Ok(review) => review.missing,
                Err(e) => vec![e.message],
            };
            let services = profile
                .services
                .iter()
                .map(|s| {
                    json!({"name":s.name,"depends_on":s.depends_on,"timeout_secs":s.timeout_secs,
                "readiness":if matches!(s.ready,Readiness::Alive){"alive"}else{"http"}})
                })
                .collect::<Vec<_>>();
            profiles.push(json!({"name":profile.name,"approved":approved,"services":services,"entry":profile.entry,"missing":missing}));
        }
        value["profiles"] = json!(profiles);
        value["approval_required"] = json!(!profiles.iter().any(|p| p["approved"] == true));
        Ok(value)
    }

    pub async fn adapter(self: &Arc<Self>, secret: &str, call: Tool) -> Result<Value> {
        use Tool::*;
        let (action, mut project) = match &call {
            ListProjects { .. } => ("list_projects", String::new()),
            RegisterProject { .. } => ("register_project", String::new()),
            GetProject { project_id } => ("get_project", project_id.clone()),
            StartProject { project_id, .. } => ("start_project", project_id.clone()),
            GetStatus { project_id, .. } => ("get_status", project_id.clone()),
            GetLogs { run_id, .. } => ("get_logs", run_id.clone()),
            StopProject { run_id } => ("stop_project", run_id.clone()),
        };
        let auth = self.store().grant(secret);
        let source = auth.as_ref().map_or_else(
            |_| "未授权接入".to_string(),
            |grant| format!("{} · {}", grant.name, &grant.grant_id[..10]),
        );
        let result = match auth {
            Ok(grant) => self.tool(&grant, call, &mut project).await,
            Err(error) => Err(error),
        };
        let code = result
            .as_ref()
            .map_or_else(|e| e.code.clone(), |_| "OK".into());
        if !project.starts_with("p_") || project.len() != 34 {
            project.clear()
        }
        self.store().audit(Audit {
            at: now(),
            source,
            project,
            action: action.into(),
            result: code,
        })?;
        self.changed();
        result
    }

    async fn tool(
        self: &Arc<Self>,
        grant: &Grant,
        call: Tool,
        audit_project: &mut String,
    ) -> Result<Value> {
        use Tool::*;
        match call {
            ListProjects { query, cursor } => {
                const PAGE: usize = 50;
                let offset = cursor
                    .as_deref()
                    .unwrap_or("0")
                    .parse::<usize>()
                    .map_err(|_| Fault::invalid("无效的分页游标"))?;
                let query = query.unwrap_or_default();
                let mut items = self
                    .store()
                    .projects()?
                    .into_iter()
                    .filter(|p| p.matches(&query) && self.visible(grant, p).is_ok())
                    .skip(offset)
                    .take(PAGE + 1)
                    .map(|p| self.summary(&p))
                    .collect::<Vec<_>>();
                let next = (items.len() > PAGE).then(|| offset.saturating_add(PAGE).to_string());
                items.truncate(PAGE);
                Ok(json!({"projects":items,"next_cursor":next}))
            }
            RegisterProject { path, summary } => {
                if !grant.permissions.register {
                    return Err(Fault::denied());
                }
                let path = core::authorized(&grant.roots, &path)?;
                if path.starts_with(&self.home) {
                    return Err(Fault::outside());
                }
                let found = core::inspect_project(&path)?;
                self.visible(grant, &found)?;
                let project = self.store().register(found, summary.as_deref(), true)?;
                self.watch_roots.notify_one();
                *audit_project = project.project_id.clone();
                self.describe(&project).await
            }
            GetProject { project_id } => {
                let p = self.store().project(&project_id)?;
                self.visible(grant, &p)?;
                self.describe(&p).await
            }
            StartProject {
                project_id,
                profile,
            } => {
                if !grant.permissions.control {
                    return Err(Fault::denied());
                }
                let project = self.store().project(&project_id)?;
                self.visible(grant, &project)?;
                let mut run = self
                    .start(&project_id, &profile, None, Some(grant.clone()))
                    .await?;
                if run.reused {
                    self.verify_status(&mut run).await?;
                }
                Ok(json!(run))
            }
            GetStatus { project_id, run_id } => {
                let p = self.store().project(&project_id)?;
                self.visible(grant, &p)?;
                let run = if let Some(id) = run_id {
                    let run = self.store().run(&id)?;
                    if run.project_id != project_id {
                        return Err(Fault::denied());
                    }
                    Some(run)
                } else {
                    self.store().last_run(&project_id, None)?
                };
                let Some(mut run) = run else {
                    return Ok(json!({"project_id":project_id,"state":"stopped","services":[]}));
                };
                self.verify_status(&mut run).await?;
                Ok(json!(run))
            }
            GetLogs {
                run_id,
                service,
                lines,
            } => {
                if !grant.permissions.logs {
                    return Err(Fault::denied());
                }
                let run = self.store().run(&run_id)?;
                *audit_project = run.project_id.clone();
                self.visible(grant, &self.store().project(&run.project_id)?)?;
                let lines = self
                    .read_logs(run, service, lines.unwrap_or(50).min(200))
                    .await?;
                Ok(json!({"run_id":run_id,"lines":lines}))
            }
            StopProject { run_id } => {
                if !grant.permissions.control {
                    return Err(Fault::denied());
                }
                let run = self.store().run(&run_id)?;
                *audit_project = run.project_id.clone();
                self.visible(grant, &self.store().project(&run.project_id)?)?;
                Ok(json!(self.stop(&run_id).await?))
            }
        }
    }
    async fn verify_status(&self, run: &mut Run) -> Result<()> {
        if run.url.is_some() {
            let record = self
                .store()
                .listener::<crate::process::Endpoint>(&run.run_id)?;
            if let Some(record) = record
                && run.url.as_ref() == Some(&record.url)
                && record.listening().await
            {
                return Ok(());
            }
            run.url = None;
            for s in &mut run.services {
                s.url = None;
            }
            run.state = State::Failed;
            run.error = Some(Fault::new(
                "PROCESS_EXITED",
                "监听进程发生变化",
                "检查项目日志并重试",
            ));
        }
        Ok(())
    }
}
