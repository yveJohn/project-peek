use super::*;
use peek::Readiness;
use std::path::Path;

fn path_text(id: &'static str, text: String) -> Div {
    div()
        .w_full()
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(rgb(INK))
        .child(SelectableText::new(id, text))
}
fn readiness(ready: &Readiness) -> String {
    match ready {
        Readiness::Alive => "进程存活".into(),
        Readiness::Http {
            port,
            path,
            status,
            https,
        } => format!(
            "{} · {}{} · {}",
            if *https { "HTTPS" } else { "HTTP" },
            port.map_or_else(|| "自动端口".into(), |v| v.to_string()),
            path,
            status.map_or_else(|| "2xx 或 3xx".into(), |v| v.to_string())
        ),
    }
}
fn pretty(command: &peek::CommandSpec) -> String {
    std::iter::once(&command.program)
        .chain(&command.args)
        .map(|s| {
            if s.is_empty() || s.contains(char::is_whitespace) {
                format!("{s:?}")
            } else {
                s.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Desk {
    pub(super) fn details(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project(&id).cloned() else {
            return;
        };
        self.message.clear();
        self.profile_name = self
            .run(&project)
            .filter(|r| {
                r.state.active()
                    || r.state == State::External
                    || project.profiles.iter().any(|p| p.name == r.profile)
            })
            .map(|r| r.profile.clone())
            .or_else(|| project.profiles.first().map(|p| p.name.clone()))
            .unwrap_or_default();
        self.tab = if self.demo { Tab::Logs } else { Tab::Overview };
        self.selection = Some(id);
        self.review = None;
        self.editor = Some(PlanEditor::new(&project, &self.profile_name, window, cx));
        self.note = area(window, cx, "写下用途和常用操作", &project.note, 3);
        self.tags = input(window, cx, "例如 阅读, 工具", &project.tags.join(", "));
        self.log_search
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.logs.clear();
        self.log_indices.clear();
        self.log_service.clear();
        self.follow = true;
        if self.demo {
            self.logs = (1..=1000)
                .map(|i| format!("{i:04}   GET /api/books?page={i}   200   {} ms", i % 20 + 2))
                .collect();
            self.log_service = "web".into();
            self.filter_logs(cx);
            self.log_scroll.scroll_to_bottom();
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn switch_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        self.message.clear();
        if let Some(id) = self.selection.clone() {
            match tab {
                Tab::Plan
                    if self.project(&id).is_some_and(|p| {
                        p.profiles.iter().any(|plan| plan.name == self.profile_name)
                    }) =>
                {
                    self.check_plan(id, self.profile_name.clone(), false, cx)
                }
                Tab::Edit if self.editor.is_none() => {
                    if let Some(p) = self.project(&id).cloned() {
                        self.editor = Some(PlanEditor::new(&p, &self.profile_name, window, cx))
                    }
                }
                Tab::Logs => self.show_logs(cx),
                _ => {}
            }
        }
        cx.notify();
    }

    fn change_profile(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.profile_name = name;
        self.editor = None;
        self.review = None;
        self.logs.clear();
        self.log_indices.clear();
        self.log_service.clear();
        self.switch_tab(self.tab, window, cx);
    }

    pub(super) fn show_logs(&mut self, cx: &mut Context<Self>) {
        self.tab = Tab::Logs;
        if let Some(run) = self.selected_run()
            && let Some(svc) = run
                .services
                .iter()
                .find(|s| s.state == State::Failed)
                .or(run.services.last())
        {
            self.log_service = svc.name.clone()
        }
        self.follow = true;
        if !self.demo {
            self.load_logs(cx)
        }
        cx.notify();
    }

    pub(super) fn filter_logs(&mut self, cx: &App) {
        let query = self.log_search.read(cx).value().to_lowercase();
        self.log_indices = self
            .logs
            .iter()
            .enumerate()
            .filter(|(_, s)| query.is_empty() || s.to_lowercase().contains(&query))
            .map(|(i, _)| i)
            .collect();
        if self.follow {
            self.log_scroll.scroll_to_bottom()
        }
    }

    pub(super) fn load_logs(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.selected_run() else {
            return;
        };
        let run_id = run.run_id.clone();
        let service = if run.services.iter().any(|s| s.name == self.log_service) {
            self.log_service.clone()
        } else if let Some(s) = run.services.last() {
            s.name.clone()
        } else {
            return;
        };
        self.log_busy = true;
        self.log_service = service.clone();
        self.rpc(
            Request::Logs {
                run_id: run_id.clone(),
                service: service.clone(),
                lines: 1000,
            },
            cx,
            move |s, lines: Vec<String>, cx| {
                s.log_busy = false;
                if s.selected_run().is_some_and(|r| r.run_id == run_id)
                    && s.log_service == service
                    && s.logs != lines
                {
                    s.logs = lines;
                    s.filter_logs(cx)
                }
            },
        );
    }

    fn log_panel(&self, cx: &mut Context<Self>) -> Div {
        if !self.demo && self.selected_run().is_none() {
            return surface().child(body("尚未运行，启动后可在这里查看每项服务的日志。"));
        }
        let mut choices = row().gap_1().flex_wrap();
        if let Some(run) = self.selected_run() {
            for (i, svc) in run.services.iter().enumerate() {
                let name = svc.name.clone();
                choices = choices.child(
                    Button::new(("log-service", i))
                        .small()
                        .label(name.clone())
                        .when(name == self.log_service, |b| b.primary())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.log_service = name.clone();
                            s.logs.clear();
                            s.log_indices.clear();
                            s.follow = true;
                            s.load_logs(cx);
                            cx.notify();
                        })),
                );
            }
        }
        let follow = self.follow;
        let mut panel = col().gap_3().child(choices).child(
            row()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&self.log_search)
                            .small()
                            .prefix(iconic("search"))
                            .cleanable(true),
                    ),
                )
                .child(
                    Button::new("follow")
                        .small()
                        .label(if follow { "暂停" } else { "跟随" })
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.follow = !s.follow;
                            if s.follow {
                                s.log_scroll.scroll_to_bottom()
                            }
                            cx.notify()
                        })),
                )
                .child(
                    Button::new("copy-logs")
                        .small()
                        .label("复制")
                        .icon(iconic("copy"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            copy(
                                s.log_indices
                                    .iter()
                                    .map(|i| s.logs[*i].as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                                cx,
                            );
                            s.message = "已复制筛选后的日志".into();
                            cx.notify();
                        })),
                )
                .child(
                    ghost("clear-logs", "trash-2", "清空该次服务日志")
                        .small()
                        .disabled(self.demo || !self.online)
                        .on_click(cx.listener(|s, _, window, cx| {
                            if let Some(run) = s.selected_run() {
                                let id = run.run_id.clone();
                                let name = s.log_service.clone();
                                confirm(window, cx, "清空本次运行日志？",
                                    format!("将删除 {name} 本次运行已保存的全部日志，包括筛选条件以外的内容。此操作无法撤销。"),
                                    "确认清空", move |s, cx| {
                                        let run_id = id.clone();
                                        let service = name.clone();
                                        s.rpc(Request::ClearLogs {run_id: run_id.clone(), service: service.clone()}, cx, move |s, _: (), cx| {
                                            s.message = "日志已清空".into();
                                            if s.selected_run().is_some_and(|r| r.run_id == run_id) && s.log_service == service {
                                                s.logs.clear();
                                                s.log_indices.clear();
                                                s.load_logs(cx);
                                            }
                                        })
                                    });
                            }
                        })),
                ),
        );
        let logs = uniform_list(
            "logs",
            self.log_indices.len(),
            cx.processor(|s, r: Range<usize>, _, _| {
                r.filter_map(|i| s.log_indices.get(i))
                    .map(|&i| {
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(0xc1ebd8))
                            .h(px(22.))
                            .whitespace_nowrap()
                            .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
                            .child(SelectableText::new(("log-line", i), s.logs[i].clone()))
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.log_scroll)
        .size_full();
        panel = panel
            .child(
                col()
                    .id("log-viewport")
                    .h(px(340.))
                    .rounded_lg()
                    .bg(rgb(INK))
                    .p_3()
                    .overflow_hidden()
                    .on_scroll(cx.listener(|s, event: &ScrollEvent, _, cx| {
                        if event.delta.pixel_delta(px(20.)).y > px(0.) {
                            s.follow = false;
                            cx.notify()
                        }
                    }))
                    .child(logs),
            )
            .child(body(format!(
                "显示 {} 行 · 最多保留最近 1000 行。复制前请检查是否仍有敏感信息。",
                self.log_indices.len()
            )));
        panel
    }

    fn open_editor(&mut self, path: &Path, cx: &mut Context<Self>) {
        let project = path.to_owned();
        let existing = self.data.runtimes.get("code").cloned().flatten();
        cx.spawn(async move |this, cx| {
            // A Finder launch often lacks the editor's command-line shim. In
            // that case let the user pick an application directly.
            #[cfg(windows)]
            let existing = existing.and_then(|path| {
                if path.extension()?.eq_ignore_ascii_case("exe") {
                    Some(path)
                } else {
                    // Never hand a project path to a batch interpreter.
                    let program = path.parent()?.parent()?.join("Code.exe");
                    program.is_file().then_some(program)
                }
            });
            let editor = match existing {
                Some(editor) => editor,
                None => {
                    let picker = rfd::AsyncFileDialog::new().set_title("选择用来打开项目的编辑器");
                    #[cfg(target_os = "macos")]
                    let picker = picker
                        .set_directory("/Applications")
                        .add_filter("应用程序", &["app"]);
                    #[cfg(windows)]
                    let picker = picker.add_filter("编辑器", &["exe"]);
                    let Some(file) = picker.pick_file().await else {
                        return;
                    };
                    file.path().to_owned()
                }
            };
            let launch = || -> std::io::Result<()> {
                #[cfg(target_os = "macos")]
                if editor
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case("app"))
                {
                    return open::with_detached(&project, editor.to_string_lossy().into_owned());
                }
                let mut cmd = std::process::Command::new(&editor);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    if !editor
                        .extension()
                        .is_some_and(|v| v.eq_ignore_ascii_case("exe"))
                    {
                        return Err(std::io::Error::other("请选择编辑器的 .exe 程序"));
                    }
                    cmd.creation_flags(0x08000000);
                }
                let mut child = cmd.arg(project).spawn()?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok(())
            };
            if let Err(e) = launch() {
                let _ = this.update(cx, |s, cx| {
                    s.message = format!("无法打开编辑器 · {e}");
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn overview(&self, p: &Project, cx: &mut Context<Self>) -> Div {
        let mut panel = col().gap_4();
        let path = p.path.clone();
        let editor = path.clone();
        let id = p.project_id.clone();
        let mut folder = surface()
            .child(heading("项目目录"))
            .child(path_text("path", path.display().to_string()))
            .child(
                row()
                    .gap_1()
                    .flex_wrap()
                    .child(
                        Button::new("folder")
                            .small()
                            .label("文件夹")
                            .icon(iconic("folder-open"))
                            .disabled(p.missing || self.demo)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Err(e) = open::that_detached(&path) {
                                    s.message = e.to_string();
                                    cx.notify()
                                }
                            })),
                    )
                    .child(
                        Button::new("editor")
                            .small()
                            .label("编辑器")
                            .icon(iconic("square-code"))
                            .disabled(p.missing || self.demo)
                            .on_click(cx.listener(move |s, _, _, cx| s.open_editor(&editor, cx))),
                    )
                    .child(
                        Button::new("copy-path")
                            .small()
                            .ghost()
                            .label("复制路径")
                            .on_click(cx.listener({
                                let path = p.path.clone();
                                move |_, _, _, cx| copy(path.display().to_string(), cx)
                            })),
                    )
                    .child(
                        Button::new("move-path")
                            .small()
                            .ghost()
                            .label("重新定位")
                            .disabled(!self.online || self.demo)
                            .on_click(cx.listener(|s, _, _, cx| s.pick(Pick::Relocate, cx))),
                    ),
            );
        if !p.description.is_empty() {
            folder = folder.child(body(p.description.clone()))
        }
        panel = panel.child(folder);
        if !p.proposed_summary.is_empty() {
            let other = id.clone();
            panel = panel.child(
                surface()
                    .child(heading("AI 提议的用途"))
                    .child(body(p.proposed_summary.clone()))
                    .child(
                        row()
                            .gap_2()
                            .child(
                                Button::new("accept-summary")
                                    .small()
                                    .primary()
                                    .label("确认使用")
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.edit(
                                            other.clone(),
                                            Patch {
                                                accept_summary: Some(true),
                                                ..Default::default()
                                            },
                                            cx,
                                        )
                                    })),
                            )
                            .child(
                                Button::new("ignore-summary")
                                    .small()
                                    .ghost()
                                    .label("忽略")
                                    .on_click(cx.listener({
                                        let id = id.clone();
                                        move |s, _, _, cx| {
                                            s.edit(
                                                id.clone(),
                                                Patch {
                                                    accept_summary: Some(false),
                                                    ..Default::default()
                                                },
                                                cx,
                                            )
                                        }
                                    })),
                            ),
                    ),
            );
        }
        let disabled = !self.online || self.demo;
        let mut notes = surface().child(heading("备注与标签"));
        if !p.ai_summary.is_empty() {
            notes = notes.child(body(format!("已确认的用途 · {}", p.ai_summary)))
        }
        let save_id = id.clone();
        panel = panel.child(
            notes
                .child(Textarea::new(&self.note).h(px(88.)))
                .child(Input::new(&self.tags))
                .child(
                    row()
                        .justify_between()
                        .child(body("备注会优先显示在卡片上。"))
                        .child(
                            Button::new("save-notes")
                                .small()
                                .primary()
                                .label("保存备注")
                                .disabled(disabled)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    let note = s.note.read(cx).value().to_string();
                                    let tags = s
                                        .tags
                                        .read(cx)
                                        .value()
                                        .split(['，', ','])
                                        .map(|x| x.trim().to_owned())
                                        .collect();
                                    s.edit(
                                        save_id.clone(),
                                        Patch {
                                            note: Some(note),
                                            tags: Some(tags),
                                            ..Default::default()
                                        },
                                        cx,
                                    )
                                })),
                        ),
                ),
        );
        let clear_id = id.clone();
        panel = panel.child(
            surface()
                .child(
                    row().justify_between().child(heading("项目封面")).child(
                        row()
                            .gap_2()
                            .child(
                                Button::new("cover")
                                    .small()
                                    .icon(iconic("image"))
                                    .label("选择图片")
                                    .disabled(disabled)
                                    .on_click(cx.listener(|s, _, _, cx| s.pick(Pick::Cover, cx))),
                            )
                            .when(p.cover.is_some(), |d| {
                                d.child(
                                    Button::new("delete-cover")
                                        .small()
                                        .label("移除封面")
                                        .disabled(disabled)
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            s.send(
                                                Request::Cover {
                                                    project_id: clear_id.clone(),
                                                    file: None,
                                                },
                                                "已移除封面",
                                                cx,
                                            )
                                        })),
                                )
                            }),
                    ),
                )
                .when_some(p.cover.as_ref(), |d, file| {
                    d.child(
                        img(file.clone())
                            .w(px(268.))
                            .h(px(151.))
                            .rounded_md()
                            .object_fit(ObjectFit::Cover),
                    )
                })
                .child(body("支持 PNG、JPEG 和 WebP。仅保存本地缩略图。")),
        );
        let archived = p.archived;
        let favorite = id.clone();
        let archive = id.clone();
        panel
            .child(
                row()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("favorite")
                            .accessibility_id("detail-favorite")
                            .small()
                            .icon(iconic("star"))
                            .label(if p.favorite { "取消收藏" } else { "收藏" })
                            .disabled(disabled)
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.favorite(favorite.clone(), cx)),
                            ),
                    )
                    .child(
                        Button::new("archive")
                            .small()
                            .icon(iconic("archive"))
                            .label(if archived { "取消归档" } else { "归档" })
                            .disabled(disabled)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.edit(
                                    archive.clone(),
                                    Patch {
                                        archived: Some(!archived),
                                        ..Default::default()
                                    },
                                    cx,
                                )
                            })),
                    )
                    .child(
                        Button::new("ignore")
                            .small()
                            .ghost()
                            .label("移出列表")
                            .disabled(disabled || self.run(p).is_some_and(|r| r.state.active()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.edit(
                                    id.clone(),
                                    Patch {
                                        ignored: Some(true),
                                        ..Default::default()
                                    },
                                    cx,
                                );
                                s.selection = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(body("归档与移出均保留源代码。移出后可在设置中恢复。"))
    }

    fn approve(&mut self, permanent: bool, launch: bool, cx: &mut Context<Self>) {
        let (Some(project_id), Some(review)) = (self.selection.clone(), self.review.as_ref())
        else {
            return;
        };
        let profile = self.profile_name.clone();
        let fingerprint = review.fingerprint.clone();
        if !permanent {
            self.start(project_id, profile, Some(fingerprint), cx);
            return;
        }
        self.rpc(
            Request::Approve {
                project_id: project_id.clone(),
                profile: profile.clone(),
                fingerprint,
            },
            cx,
            move |s, _: (), cx| {
                if s.selection.as_ref() == Some(&project_id) && s.profile_name == profile {
                    if let Some(review) = &mut s.review {
                        review.approved = true;
                    }
                    s.message = "已信任此启动方案".into();
                }
                if launch {
                    s.start(project_id, profile, None, cx)
                }
            },
        );
    }

    fn plan_panel(&self, p: &Project, cx: &mut Context<Self>) -> Div {
        let mut panel = col().gap_3();
        for hint in &p.hints {
            panel = panel.child(body(hint.clone()))
        }
        if self
            .selected_run()
            .is_some_and(|r| r.state.active() || r.state == State::External)
            && !p.profiles.iter().any(|plan| plan.name == self.profile_name)
        {
            return panel.child(body(
                "项目已移除此启动方案。现有运行仍可查看日志，停止后请重新选择方案。",
            ));
        }
        if p.profiles.is_empty() {
            return panel
                .child(heading("尚未配置启动方案"))
                .child(body(
                    "指定运行程序、工作目录和就绪条件后，再确认是否允许运行。",
                ))
                .child(
                    Button::new("configure")
                        .primary()
                        .label("配置启动")
                        .on_click(cx.listener(|s, _, w, cx| s.switch_tab(Tab::Edit, w, cx))),
                );
        }
        let Some(review) = &self.review else {
            return panel.child(body(if self.message.is_empty() {
                "正在读取启动方案…"
            } else {
                "无法读取方案，请检查路径或编辑配置。"
            }));
        };
        let disabled = self.demo || !self.online;
        let busy = self
            .selected_run()
            .is_some_and(|r| r.state.active() || r.state == State::External);
        let active = p
            .profiles
            .iter()
            .find(|profile| profile.name == self.profile_name);
        panel = panel.child(
            row()
                .justify_between()
                .child(heading(review.source.clone()))
                .child(label(
                    if review.approved {
                        "已信任"
                    } else {
                        "等待审批"
                    },
                    13.,
                    if review.approved { PINE } else { 0xa26621 },
                )),
        );
        if !review.missing.is_empty() {
            panel = panel.child(
                body(format!(
                    "缺少 {}。请自行准备依赖，或编辑启动方案。",
                    review.missing.join("、")
                ))
                .text_color(rgb(0xad4c38)),
            );
        }
        for (i, step) in review.services.iter().enumerate() {
            let deps = if step.depends_on.is_empty() {
                "可独立启动".into()
            } else {
                format!("等待 {} 就绪", step.depends_on.join("、"))
            };
            let entry = active.and_then(|profile| profile.entry.as_ref()) == Some(&step.name);
            let mut card = surface()
                .child(
                    row()
                        .justify_between()
                        .child(heading(format!(
                            "{}   {}{}",
                            i + 1,
                            step.name,
                            if entry { " · 访问入口" } else { "" }
                        )))
                        .child(label(deps, 12., QUIET)),
                )
                .child(body(step.cwd.display().to_string()))
                .child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(rgb(INK))
                        .text_color(rgb(0xc5f0df))
                        .text_size(px(13.))
                        .child(SelectableText::new(("cmd", i), pretty(&step.command))),
                )
                .child(body(readiness(&step.ready)));
            for script in &step.scripts {
                card = card.child(body(script.clone()).text_color(rgb(INK)));
            }
            if let Some(cmd) = &step.stop {
                card = card.child(body(format!("停止 · {}", pretty(cmd))))
            }
            for (key, reference) in &step.env {
                card = card.child(body(format!("{key} ← {reference}")))
            }
            panel = panel.child(card)
        }
        let files = review
            .inputs
            .iter()
            .map(|file| {
                file.strip_prefix(&p.path)
                    .unwrap_or(file)
                    .display()
                    .to_string()
            })
            .collect::<Vec<_>>();
        if !files.is_empty() {
            panel = panel.child(body(format!("关联文件 · {}", files.join("、"))))
        }
        panel=panel.child(body("信任意味着允许此项目运行代码，无法保证代码安全。清单、脚本、锁文件或工作目录变化后需要重新确认。"));
        let mut actions = row().gap_2().flex_wrap();
        if review.approved {
            let project_id = p.project_id.clone();
            actions = actions.child(
                Button::new("untrust")
                    .small()
                    .label("撤销信任")
                    .disabled(disabled)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.send(
                            Request::Untrust {
                                project_id: project_id.clone(),
                                profile: s.profile_name.clone(),
                            },
                            "已撤销信任",
                            cx,
                        );
                        if let Some(review) = &mut s.review {
                            review.approved = false;
                        }
                    })),
            );
        } else {
            let blocked = busy || disabled || !review.missing.is_empty();
            actions = actions
                .child(
                    Button::new("trust-start")
                        .primary()
                        .label("信任并启动")
                        .disabled(blocked)
                        .on_click(cx.listener(|s, _, _, cx| s.approve(true, true, cx))),
                )
                .child(
                    Button::new("once")
                        .label("仅运行一次")
                        .disabled(blocked)
                        .on_click(cx.listener(|s, _, _, cx| s.approve(false, true, cx))),
                )
                .child(
                    Button::new("trust")
                        .label("仅信任")
                        .disabled(disabled)
                        .on_click(cx.listener(|s, _, _, cx| s.approve(true, false, cx))),
                )
                .child(
                    Button::new("cancel-approval")
                        .ghost()
                        .label("取消")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.selection = None;
                            cx.notify()
                        })),
                );
        }
        panel.child(actions)
    }
    fn run_bar(&self, p: &Project, cx: &mut Context<Self>) -> Div {
        let run = self.selected_run();
        let state = run.map_or(State::Stopped, |r| r.state);
        let mut panel = col().gap_2().flex_none().px_5().pb_3();
        let mut controls = row().gap_2().w_full().flex_wrap();
        let disabled = !self.online || self.demo;
        let configured = p.profiles.iter().any(|plan| plan.name == self.profile_name);
        let mut choices: Vec<_> = p
            .profiles
            .iter()
            .map(|v| (v.name.clone(), v.name.clone(), v.name == self.profile_name))
            .collect();
        // An edited manifest must never remove the only way of stopping an
        // existing instance. Keep live profiles in the picker until they end.
        for old in self.data.runs.iter().filter(|r| {
            r.project_id == p.project_id
                && (r.state.active() || r.state == State::External)
                && !p.profiles.iter().any(|plan| plan.name == r.profile)
        }) {
            choices.push((
                format!("{} · 原实例", old.profile),
                old.profile.clone(),
                old.profile == self.profile_name,
            ));
        }
        if !choices.is_empty() {
            controls = controls.child(menu(
                Button::new("profile")
                    .icon(iconic("chevron-down"))
                    .label(self.profile_name.clone())
                    .small(),
                choices,
                cx,
                Self::change_profile,
            ));
        }
        controls = controls.child(label(
            if p.missing {
                "路径失效"
            } else if !configured && !state.active() && state != State::External {
                "未配置"
            } else {
                state.label()
            },
            13.,
            QUIET,
        ));
        controls = controls.child(div().flex_1());
        if let Some(r) = run
            && let Some(address) = r.url.clone()
        {
            let rid = r.run_id.clone();
            controls = controls.child(
                Button::new("visit")
                    .primary()
                    .small()
                    .icon(iconic("arrow-up-right"))
                    .label("访问")
                    .disabled(disabled)
                    .on_click(cx.listener(move |s, _, _, cx| s.visit(rid.clone(), cx))),
            );
            panel = panel.child(
                row()
                    .gap_2()
                    .child(label(address.clone(), 13., PINE).flex_1())
                    .child(
                        ghost("copy-url", "copy", "复制地址")
                            .small()
                            .on_click(cx.listener(move |_, _, _, cx| copy(address.clone(), cx))),
                    ),
            );
        }
        if let Some(r) = run.filter(|r| r.state.active()) {
            if configured && !p.missing && matches!(state, State::Ready | State::Partial) {
                let r = r.clone();
                controls = controls.child(
                    Button::new("restart")
                        .small()
                        .label("重启")
                        .disabled(disabled)
                        .on_click(cx.listener(move |s, _, _, cx| s.restart(r.clone(), cx))),
                );
            }
            let rid = r.run_id.clone();
            controls = controls.child(
                Button::new("stop")
                    .small()
                    .label(if state == State::Starting {
                        "取消启动"
                    } else {
                        "全部停止"
                    })
                    .disabled(disabled || state == State::Stopping)
                    .on_click(cx.listener(move |s, _, _, cx| s.stop(rid.clone(), cx))),
            );
            let elapsed = if state == State::Starting {
                format!(
                    "  ·  已等待 {} 秒",
                    peek::now().saturating_sub(r.started_at)
                )
            } else {
                String::new()
            };
            panel = panel.child(body(format!(
                "{}{}",
                r.services
                    .iter()
                    .map(|v| format!("{} {}", v.name, v.state.label()))
                    .collect::<Vec<_>>()
                    .join("   /   "),
                elapsed
            )));
        } else if state != State::External {
            let id = p.project_id.clone();
            if p.missing {
                controls = controls.child(
                    Button::new("relocate")
                        .small()
                        .label("重新定位")
                        .disabled(disabled)
                        .on_click(cx.listener(|s, _, _, cx| s.pick(Pick::Relocate, cx))),
                );
            } else if configured {
                let web = p
                    .profiles
                    .iter()
                    .any(|v| v.name == self.profile_name && v.entry.is_some());
                let label = if state == State::Failed {
                    "重试"
                } else if web {
                    "启动并访问"
                } else {
                    "启动"
                };
                controls = controls.child(
                    Button::new("start")
                        .small()
                        .primary()
                        .icon(iconic("play"))
                        .label(label)
                        .disabled(
                            disabled
                                || self.tab == Tab::Edit
                                || self.tab == Tab::Plan
                                    && self.review.as_ref().is_none_or(|r| !r.approved),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.check_plan(id.clone(), s.profile_name.clone(), true, cx)
                        })),
                );
            }
        }
        if let Some(error) = run.and_then(|r| r.error.as_ref()) {
            panel = panel.child(
                body(format!("{} · {}", error.message, error.next_action))
                    .text_color(rgb(0xac4936)),
            );
        }
        panel.child(controls)
    }

    pub(super) fn drawer(&self, p: &Project, cx: &mut Context<Self>) -> impl IntoElement {
        let close = |s: &mut Self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>| {
            s.selection = None;
            s.message.clear();
            w.focus(&s.focus, cx);
            cx.notify();
        };
        let tabs = [
            (Tab::Overview, "概览"),
            (Tab::Plan, "启动方案"),
            (Tab::Edit, "编辑配置"),
            (Tab::Logs, "日志"),
        ];
        let content = match self.tab {
            Tab::Overview => self.overview(p, cx),
            Tab::Plan => self.plan_panel(p, cx),
            Tab::Edit => self.edit_panel(cx),
            Tab::Logs => self.log_panel(cx),
        };
        row()
            .absolute()
            .inset_0()
            .bg(rgba(0x12222140))
            .occlude()
            .justify_end()
            .child(
                div()
                    .id("dismiss")
                    .flex_1()
                    .h_full()
                    .on_click(cx.listener(close)),
            )
            .child(
                col()
                    .w(px(536.))
                    .h_full()
                    .bg(rgb(PAPER))
                    .border_l_1()
                    .border_color(rgb(RULE))
                    .child(
                        row()
                            .flex_none()
                            .px_5()
                            .py_4()
                            .gap_2()
                            .child(
                                label(p.name.clone(), 21., INK)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex_1(),
                            )
                            .child(ghost("close-detail", "x", "关闭").on_click(cx.listener(close))),
                    )
                    .child(self.run_bar(p, cx))
                    .child(
                        row()
                            .gap_2()
                            .px_5()
                            .pb_3()
                            .flex_none()
                            .border_b_1()
                            .border_color(rgb(RULE))
                            .children(tabs.into_iter().map(|(tab, title)| {
                                Button::new(title)
                                    .label(title)
                                    .small()
                                    .when_else(self.tab == tab, |b| b.primary(), |b| b.ghost())
                                    .on_click(
                                        cx.listener(move |s, _, w, cx| s.switch_tab(tab, w, cx)),
                                    )
                            })),
                    )
                    .when(!self.message.is_empty(), |d| {
                        let error = self.message == self.last_error;
                        d.child(
                            body(self.message.clone())
                                .bg(rgb(if error { 0xffeee8 } else { 0xe2f3eb }))
                                .px_5()
                                .py_2()
                                .text_color(rgb(if error { 0xa44029 } else { PINE }))
                                .flex_none(),
                        )
                    })
                    .child(
                        div()
                            .id(("detail-body", self.tab as usize))
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_5()
                            .child(content),
                    ),
            )
    }
}
