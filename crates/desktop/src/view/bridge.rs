use super::*;
use serde::de::DeserializeOwned;
use std::{sync::LazyLock, time::Duration};
use tokio::runtime::Runtime;

pub(super) static IO: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("peek-ipc")
        .enable_all()
        .build()
        .expect("desktop runtime")
});

/// Keep JSON decoding, named pipe/socket I/O and reconnection off the window thread.
async fn subscribe(client: peek::Client, tx: async_channel::Sender<peek::Result<Snapshot>>) {
    let mut delay = 1;
    let mut after = None;
    while !tx.is_closed() {
        if let Some(revision) = after {
            match client
                .call::<u64>(Request::Changes { after: revision })
                .await
            {
                Ok(version) if version == revision => continue,
                Ok(_) => {}
                Err(e) => {
                    let _ = tx.send(Err(e)).await;
                    after = None;
                    continue;
                }
            }
        }
        // A snapshot at the returned revision also repairs gaps and new daemon epochs.
        match client.call::<Snapshot>(Request::Snapshot).await {
            Ok(snapshot) => {
                after = Some(snapshot.revision);
                delay = 1;
                if tx.send(Ok(snapshot)).await.is_err() {
                    break;
                }
            }
            Err(e) => {
                if tx.send(Err(e)).await.is_err() {
                    break;
                }
                after = None;
                tokio::time::sleep(Duration::from_secs(delay)).await;
                delay = (delay * 2).min(8);
            }
        }
    }
}

impl Desk {
    pub(super) fn connect(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        let Ok(client) = peek::Client::desktop() else {
            self.message = "无法读取应用数据目录".into();
            return;
        };
        let (tx, rx) = async_channel::bounded(2);
        IO.spawn(subscribe(client, tx));
        cx.spawn(async move |this, cx| {
            while let Ok(result) = rx.recv().await {
                if this
                    .update(cx, |s, cx| match result {
                        Ok(data) => {
                            if !s.online {
                                s.message.clear()
                            }
                            s.online = true;
                            s.data = data;
                            s.refresh(cx);
                            s.open_pending(cx);
                        }
                        Err(e) => {
                            s.online = false;
                            s.message = e.message;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
                if this
                    .update(cx, |s, cx| {
                        if !s.online {
                            return;
                        }
                        if s.data.runs.iter().any(|r| r.state == State::Starting) {
                            cx.notify()
                        }
                        if s.selection.is_some() && s.tab == Tab::Logs && s.follow && !s.log_busy {
                            s.load_logs(cx)
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn rpc<T: DeserializeOwned + Send + 'static>(
        &mut self,
        request: Request,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.demo {
            self.message = "演示模式不会修改本机项目".into();
            cx.notify();
            return;
        }
        if !self.online {
            self.message = "正在重新连接，请稍候".into();
            cx.notify();
            return;
        }
        let start = match &request {
            Request::Start {
                project_id,
                profile,
                ..
            } => {
                let key = (project_id.clone(), profile.clone());
                if !self.pending_starts.insert(key.clone()) {
                    return;
                }
                Some(key)
            }
            _ => None,
        };
        let work = IO.spawn(async move {
            let client =
                peek::Client::desktop().map_err(|e| peek::Fault::transport(e.to_string()))?;
            client.call::<T>(request).await
        });
        cx.spawn(async move |this, cx| {
            let result = work
                .await
                .unwrap_or_else(|e| Err(peek::Fault::transport(e.to_string())));
            let _ = this.update(cx, |s, cx| {
                if let Some(key) = &start {
                    s.pending_starts.remove(key);
                }
                match result {
                    Ok(value) => done(s, value, cx),
                    Err(e) => {
                        s.log_busy = false;
                        s.message = format!("{} · {}", e.message, e.next_action);
                        s.last_error.clone_from(&s.message);
                        if e.code == "PORT_IN_USE"
                            && let Some((id, name)) = start
                        {
                            s.port_conflict = Some((id, name, e.service.unwrap_or_default()));
                        }
                        if e.code == "DAEMON_UNAVAILABLE" {
                            s.online = false;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn send(
        &mut self,
        request: Request,
        feedback: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.rpc(request, cx, move |s, _: serde_json::Value, _| {
            s.message = feedback.into()
        });
    }
    pub(super) fn edit(&mut self, project_id: String, patch: peek::Patch, cx: &mut Context<Self>) {
        self.send(Request::Edit { project_id, patch }, "已保存", cx);
    }
    pub(super) fn select_directories(&mut self, scan: bool, cx: &mut Context<Self>) {
        if !self.online || self.demo {
            return;
        }
        cx.spawn(async move |this, cx| {
            let dialog = rfd::AsyncFileDialog::new();
            let paths = if scan {
                dialog
                    .set_title("选择要扫描的开发目录")
                    .pick_folders()
                    .await
                    .unwrap_or_default()
            } else {
                dialog
                    .set_title("添加单个项目")
                    .pick_folder()
                    .await
                    .into_iter()
                    .collect()
            };
            if paths.is_empty() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.navigate(Page::All, cx);
                if scan {
                    s.send(
                        Request::Scan {
                            roots: paths.iter().map(|p| p.path().to_owned()).collect(),
                        },
                        "已开始扫描",
                        cx,
                    );
                } else {
                    s.rpc(
                        Request::Add {
                            path: paths[0].path().to_owned(),
                        },
                        cx,
                        |s, p: Project, _| {
                            s.message = format!("已添加 {}", p.name);
                            if p.ignored {
                                s.message = "此目录已被移出，请在设置中恢复".into();
                            } else {
                                s.reveal = Some(p.project_id);
                            }
                        },
                    )
                }
            });
        })
        .detach();
    }
    pub(super) fn pick(&mut self, kind: Pick, cx: &mut Context<Self>) {
        if !self.online || self.demo {
            return;
        }
        let selected = self.selection.clone();
        cx.spawn(async move |this, cx| {
            let picker = rfd::AsyncFileDialog::new();
            let item = match kind {
                Pick::Cover => {
                    picker
                        .set_title("选择封面")
                        .add_filter("图片", &["jpg", "jpeg", "png", "webp"])
                        .pick_file()
                        .await
                }
                Pick::Program => picker.set_title("选择可执行文件").pick_file().await,
                Pick::Relocate => picker.set_title("重新定位项目").pick_folder().await,
                Pick::Grant => {
                    picker
                        .set_title("选择授权给此接入的目录")
                        .pick_folder()
                        .await
                }
            };
            if let Some(item) = item {
                let path = item.path().to_owned();
                let _ = this.update(cx, |s, cx| {
                    if matches!(kind, Pick::Grant) {
                        s.grant_roots.insert(path);
                        cx.notify();
                        return;
                    }
                    let Some(project_id) = selected.filter(|id| s.selection.as_ref() == Some(id))
                    else {
                        return;
                    };
                    match kind {
                        Pick::Cover => s.send(
                            Request::Cover {
                                project_id,
                                file: Some(path),
                            },
                            "封面已更新",
                            cx,
                        ),
                        Pick::Relocate => s.send(
                            Request::Relocate { project_id, path },
                            "已重新定位，请重新确认启动方案",
                            cx,
                        ),
                        Pick::Program => s.pending_program = Some(path),
                        Pick::Grant => unreachable!(),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    pub(super) fn perform(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.demo {
            self.details(id, window, cx);
            return;
        }
        let Some(p) = self.project(&id) else { return };
        if p.missing
            && !self
                .run(p)
                .is_some_and(|r| r.state.active() || r.state == State::External)
        {
            self.details(id, window, cx);
            self.pick(Pick::Relocate, cx);
            return;
        }
        if let Some(r) = self.run(p) {
            let rid = r.run_id.clone();
            match r.state {
                State::Ready | State::External if r.url.is_some() => {
                    self.visit(rid, cx);
                    return;
                }
                State::Waiting | State::Starting => {
                    self.stop(rid, cx);
                    return;
                }
                State::Stopping => return,
                State::Failed | State::Partial | State::Ready => {
                    self.details(id, window, cx);
                    self.show_logs(cx);
                    return;
                }
                _ => {}
            }
        }
        let conflict = p.hints.iter().any(|h| h.contains("冲突")) && !p.manual_profiles;
        if p.profiles.is_empty() || conflict {
            let empty = p.profiles.is_empty();
            self.details(id, window, cx);
            if empty {
                self.tab = Tab::Edit
            }
            return;
        }
        let name = p.profiles[0].name.clone();
        self.check_plan(id, name, true, cx)
    }
    pub(super) fn check_plan(
        &mut self,
        id: String,
        name: String,
        launch: bool,
        cx: &mut Context<Self>,
    ) {
        if self.demo {
            return;
        }
        self.message.clear();
        if !launch {
            self.review = None;
        }
        self.rpc(
            Request::Review {
                project_id: id.clone(),
                profile: name.clone(),
            },
            cx,
            move |s, review: peek::Review, cx| {
                if launch && review.approved && review.missing.is_empty() {
                    s.start(id, name, None, cx);
                } else if launch {
                    s.pending_review = Some((id, name, review));
                } else if s.selection.as_ref() == Some(&id) && s.profile_name == name {
                    s.review = Some(review)
                }
            },
        )
    }
    pub(super) fn start(
        &mut self,
        id: String,
        name: String,
        once: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.message = "正在启动…".into();
        self.rpc(
            Request::Start {
                project_id: id,
                profile: name,
                once,
            },
            cx,
            |s, run: Run, cx| {
                if run.state == State::Ready || run.state == State::External {
                    if run.url.is_some() {
                        s.visit(run.run_id, cx);
                    }
                } else if run.state == State::Starting {
                    s.pending_open.insert(run.run_id);
                    s.open_pending(cx);
                }
            },
        )
    }
    fn open_pending(&mut self, cx: &mut Context<Self>) {
        let mut visits = vec![];
        for r in &self.data.runs {
            if !matches!(r.state, State::Starting | State::Waiting)
                && self.pending_open.remove(&r.run_id)
            {
                if r.state == State::Ready {
                    self.message = "服务已就绪".into();
                    if r.url.is_some() {
                        visits.push(r.run_id.clone())
                    }
                } else if let Some(e) = &r.error {
                    self.message = format!("{} · {}", e.message, e.next_action);
                    self.last_error.clone_from(&self.message);
                } else {
                    self.message = "已停止".into()
                }
            }
        }
        for run in visits {
            self.visit(run, cx)
        }
    }
    pub(super) fn visit(&mut self, run_id: String, cx: &mut Context<Self>) {
        self.rpc(Request::Visit { run_id }, cx, |s, url: String, cx| {
            if !url.starts_with("http://127.0.0.1:")
                && !url.starts_with("https://127.0.0.1:")
                && !url.starts_with("http://[::1]:")
                && !url.starts_with("https://[::1]:")
            {
                s.message = "拒绝非本机地址".into();
                return;
            }
            #[cfg(all(feature = "ui-driver", debug_assertions))]
            if std::env::var_os("GPUI_KIT_DRIVER").is_some()
                && std::env::var_os("PROJECT_PEEK_HOME").is_some()
            {
                use std::io::Write;
                if let Ok(dir) = peek::data_dir()
                    && let Ok(mut f) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(dir.join("test-visits"))
                {
                    let _ = writeln!(f, "{url}");
                }
                if std::env::var("PEEK_TEST_BROWSER").as_deref() != Ok("1") {
                    return;
                }
            }
            cx.open_url(&url);
            s.message = url;
        })
    }
    pub(super) fn stop(&mut self, run_id: String, cx: &mut Context<Self>) {
        self.pending_open.remove(&run_id);
        self.rpc(Request::Stop { run_id }, cx, |s, r: Run, _| {
            s.message = if r.state == State::Stopped {
                "服务已停止"
            } else {
                "正在停止服务…"
            }
            .into();
        });
    }
    pub(super) fn restart(&mut self, run: Run, cx: &mut Context<Self>) {
        self.pending_open.remove(&run.run_id);
        self.rpc(
            Request::Stop { run_id: run.run_id },
            cx,
            move |s, r: Run, cx| {
                if r.state == State::Stopped {
                    s.check_plan(r.project_id, r.profile, true, cx);
                }
            },
        );
    }
    pub(crate) fn quit(&mut self, cx: &mut Context<Self>) {
        use rfd::{AsyncMessageDialog, MessageButtons, MessageDialogResult as Answer};
        if self.demo || !self.online {
            cx.quit();
            return;
        }
        if !self.data.runs.iter().any(|r| r.state.active()) {
            self.rpc(
                Request::Shutdown {
                    stop_services: false,
                },
                cx,
                |_, _: (), cx| cx.quit(),
            );
            return;
        }
        cx.spawn(async move |this, cx| {
            let stop = "停止托管服务并退出".to_owned();
            let keep = "保留后台运行".to_owned();
            let answer = AsyncMessageDialog::new()
                .set_title(format!("退出 {}", peek::DISPLAY_NAME))
                .set_description("还有托管服务在运行。")
                .set_buttons(MessageButtons::YesNoCancelCustom(
                    stop.clone(),
                    keep.clone(),
                    "取消".into(),
                ))
                .show()
                .await;
            let _ = this.update(cx, |s, cx| {
                if answer == Answer::Yes || answer == Answer::Custom(stop) {
                    s.rpc(
                        Request::Shutdown {
                            stop_services: true,
                        },
                        cx,
                        |_, _: (), cx| cx.quit(),
                    )
                } else if answer == Answer::No || answer == Answer::Custom(keep) {
                    cx.quit()
                }
            });
        })
        .detach();
    }
}
