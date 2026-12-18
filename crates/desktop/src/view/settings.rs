use super::*;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
use std::path::Path;

const RULES: &str = "创建或接手本地项目时，先通过 project-peek MCP 查询或登记，检查是否已有运行实例。优先使用已批准的 dev 方案。启动后每秒查询一次状态，确认就绪后只返回已验证的地址。需要审批时提示用户，不要另开终端绕过审批或重复启动。除非用户要求停止，交付后保留运行实例。";

fn config(path: &Path, id: &str, codex: bool) -> String {
    if codex {
        let mut table = toml::Table::new();
        table.insert("command".into(), path.display().to_string().into());
        table.insert(
            "args".into(),
            toml::Value::Array(vec!["--grant".into(), id.into()]),
        );
        format!(
            "[mcp_servers.project-peek]\n{}",
            toml::to_string(&table).expect("valid TOML")
        )
    } else {
        serde_json::to_string_pretty(&serde_json::json!({"mcpServers":{"project-peek":{
            "type":"stdio","command":path,"args":["--grant",id]
        }}}))
        .expect("valid MCP settings")
    }
}

fn page_head(title: &str, description: &str) -> Div {
    col()
        .gap_1()
        .flex_none()
        .child(label(title.to_owned(), 23., INK).font_weight(FontWeight::SEMIBOLD))
        .child(body(description.to_owned()))
}

fn timestamp(t: u64) -> String {
    let Ok(dt) = time::OffsetDateTime::from_unix_timestamp(t as i64) else {
        return "—".into();
    };
    let local =
        dt.to_offset(time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC));
    format!(
        "{:02}-{:02}  {:02}:{:02}",
        local.month() as u8,
        local.day(),
        local.hour(),
        local.minute()
    )
}

impl Desk {
    pub(super) fn roots_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.demo || !self.online;
        let mut folders = surface().child(
            row().justify_between().child(heading("开发目录")).child(
                Button::new("add-root")
                    .primary()
                    .label("添加目录")
                    .icon(iconic("folder-plus"))
                    .disabled(disabled)
                    .on_click(cx.listener(|s, _, _, cx| s.select_directories(true, cx))),
            ),
        );
        if self.data.roots.is_empty() {
            folders = folders.child(body(
                "还没有扫描目录。可以一次选择多个文件夹，也可以单独添加项目。",
            ));
        }
        for (n, path) in self.data.roots.iter().cloned().enumerate() {
            folders = folders.child(
                row()
                    .gap_3()
                    .border_t_1()
                    .border_color(rgb(RULE))
                    .pt_3()
                    .child(iconic("folder").text_color(rgb(PINE)))
                    .child(label(path.display().to_string(), 13., INK).flex_1())
                    .child(
                        Button::new(("forget-root", n))
                            .ghost()
                            .small()
                            .label("停止扫描")
                            .disabled(disabled)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.send(
                                    Request::RemoveRoot { path: path.clone() },
                                    "已停止监听此目录，原项目仍保留",
                                    cx,
                                )
                            })),
                    ),
            );
        }
        let scan = &self.data.scan;
        let mut report=surface().child(heading(if scan.running{"正在扫描"}else{"扫描记录"}))
            .child(body(format!("已检查 {} 个目录，发现 {} 个项目。{}",scan.examined,scan.found,scan.finished_at.map_or(String::new(),|at|format!("上次完成于 {}",timestamp(at))))))
            .child(body("自动跳过依赖、构建目录、缓存与目录联接。停止扫描不会删除源代码，也不会自动撤销独立的 MCP 授权。"));
        if !scan.skipped.is_empty() {
            report = report.child(
                Button::new("skip-toggle")
                    .small()
                    .label(format!(
                        "{}跳过原因（{}）",
                        if self.show_skips { "收起" } else { "查看" },
                        scan.skipped.len()
                    ))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.show_skips = !s.show_skips;
                        cx.notify()
                    })),
            );
            if self.show_skips {
                report = report.child(
                    col()
                        .id("skipped-rows")
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .children(scan.skipped.iter().enumerate().map(|(n, entry)| {
                            div()
                                .py_1()
                                .text_size(px(12.))
                                .child(SelectableText::new(("skip", n), entry.clone()))
                        })),
                );
            }
        }
        col()
            .id("roots")
            .p_6()
            .gap_4()
            .size_full()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .child(page_head(
                "扫描目录",
                "只在选定的目录内识别本机项目。扫描期间可以继续搜索和使用现有项目。",
            ))
            .child(folders)
            .child(report)
    }

    pub(super) fn settings_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.demo || !self.online;
        let enabled = self.data.mcp_enabled;
        let mut page=col().id("settings").p_6().gap_4().size_full().min_h_0().flex_1().overflow_y_scroll()
            .child(page_head("设置","管理本机 AI 接入、项目可见性与运行环境。"))
            .child(surface().child(row().justify_between()
                .child(heading("本地 MCP 服务"))
                .child(Switch::new("mcp").checked(enabled).disabled(disabled).label(if enabled{"已开启"}else{"已关闭"})
                    .on_click(cx.listener(|s,on:&bool,_,cx|s.send(Request::EnableMcp{enabled:*on},"MCP 权限已更新",cx)))))
                .child(body("关闭后所有接入立即失去工具访问权。授权只约束本工具，无法限制拥有独立终端权限的客户端。")));
        if enabled {
            page = page.child(self.grant_form(cx));
        }
        for (i, grant) in self.data.grants.iter().enumerate() {
            let mut permissions = vec!["查看"];
            if grant.permissions.register {
                permissions.push("登记")
            }
            if grant.permissions.control {
                permissions.push("启停")
            }
            if grant.permissions.logs {
                permissions.push("日志")
            }
            let gid = grant.grant_id.clone();
            let grant_name = grant.name.clone();
            let mut actions = row().flex_wrap().gap_2();
            for (codex, title) in [(true, "复制 Codex 配置"), (false, "复制 Claude Code 配置")]
            {
                let grant_id = gid.clone();
                actions = actions.child(
                    Button::new((if codex { "codex" } else { "claude" }, i))
                        .small()
                        .label(title)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            match peek::sibling("project-peek-mcp") {
                                Ok(path) if path.is_file() => {
                                    copy(config(&path, &grant_id, codex), cx);
                                    s.message = "已复制接入配置".into()
                                }
                                _ => s.message = "找不到 MCP 适配器，请检查安装目录".into(),
                            }
                            cx.notify();
                        })),
                );
            }
            let test = gid.clone();
            actions = actions
                .child(
                    Button::new(("test-grant", i))
                        .small()
                        .label("测试连接")
                        .disabled(!enabled || disabled)
                        .on_click(cx.listener(move |s, _, _, cx| s.test_grant(test.clone(), cx))),
                )
                .child(
                    Button::new(("revoke", i))
                        .ghost()
                        .small()
                        .label("撤销接入")
                        .disabled(disabled)
                        .on_click(cx.listener(move |_, _, window, cx| {
                            let gid = gid.clone();
                            confirm(window, cx, "撤销这项接入？",
                                format!("「{grant_name}」将不能再用原配置查询或管理项目。已启动的服务会继续运行。"),
                                "确认撤销", move |s, cx| {
                                    s.send(Request::Revoke {grant_id: gid.clone()}, "凭据已撤销", cx)
                                });
                        })),
                );
            page = page.child(
                surface()
                    .child(
                        row()
                            .justify_between()
                            .child(heading(grant.name.clone()))
                            .child(label(permissions.join(" · "), 13., PINE)),
                    )
                    .children(
                        grant
                            .roots
                            .iter()
                            .map(|p| label(p.display().to_string(), 13., QUIET)),
                    )
                    .child(actions),
            );
        }
        if enabled || !self.data.grants.is_empty() {
            page = page.child(
                surface()
                    .child(
                        row()
                            .justify_between()
                            .child(heading("建议的 AI 工作规则"))
                            .child(
                                Button::new("copy-instructions")
                                    .small()
                                    .icon(iconic("copy"))
                                    .label("复制规则")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        copy(RULES, cx);
                                        s.message = "已复制规则".into();
                                        cx.notify()
                                    })),
                            ),
                    )
                    .child(body(RULES)),
            );
        }
        let mut ignored = surface().child(heading("已移出的项目"));
        let mut count = 0;
        for (i, p) in self
            .data
            .projects
            .iter()
            .enumerate()
            .filter(|(_, p)| p.ignored)
        {
            let id = p.project_id.clone();
            ignored = ignored.child(
                row()
                    .gap_3()
                    .child(label(p.path.display().to_string(), 13., QUIET).flex_1())
                    .child(
                        Button::new(("restore", i))
                            .small()
                            .label("恢复")
                            .disabled(disabled)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.edit(
                                    id.clone(),
                                    Patch {
                                        ignored: Some(false),
                                        ..Default::default()
                                    },
                                    cx,
                                )
                            })),
                    ),
            );
            count += 1;
        }
        if count == 0 {
            ignored = ignored.child(body("移出的项目会保留在这里，重新扫描不会再次添加。"))
        }
        page = page.child(ignored);
        let mut runtimes = surface().child(heading("运行环境")).child(body(
            "检测后台可使用的程序。缺少的工具不会自动安装，可在项目的启动配置中单独选择程序。",
        ));
        for (name, path) in &self.data.runtimes {
            runtimes = runtimes.child(
                row()
                    .gap_3()
                    .child(label(name.clone(), 13., INK).w(px(96.)))
                    .child(
                        label(
                            path.as_deref()
                                .map_or_else(|| "未检测到".into(), |p| p.display().to_string()),
                            13.,
                            if path.is_some() { PINE } else { QUIET },
                        )
                        .flex_1(),
                    ),
            );
        }
        page = page.child(runtimes);
        let mut history = surface().child(heading("最近操作"));
        let mut header = TableRow::new();
        for title in ["时间", "来源", "项目", "操作", "结果"] {
            header = header.child(TableHead::new().child(title));
        }
        let mut rows = TableBody::new();
        for audit in &self.data.audit {
            let project = self
                .project(&audit.project)
                .map_or("—", |p| p.name.as_str());
            let result_color = if audit.result == "OK" { PINE } else { 0xac4d33 };
            let mut cells = TableRow::new();
            for (value, color) in [
                (timestamp(audit.at), QUIET),
                (audit.source.clone(), INK),
                (project.to_owned(), QUIET),
                (audit.action.clone(), INK),
                (audit.result.clone(), result_color),
            ] {
                cells = cells.child(
                    TableCell::new()
                        .child(div().text_size(px(12.)).text_color(rgb(color)).child(value)),
                );
            }
            rows = rows.child(cells);
        }
        if self.data.audit.is_empty() {
            history = history.child(body("暂无调用或审批记录。"))
        } else {
            history = history.child(
                Table::new()
                    .small()
                    .id("audit-table")
                    .accessibility_label("最近操作")
                    .child(TableHeader::new().child(header))
                    .child(rows),
            );
        }
        page.child(history)
    }

    fn grant_form(&self, cx: &mut Context<Self>) -> Div {
        let mut form = surface()
            .child(heading("创建客户端接入"))
            .child(Input::new(&self.grant_name))
            .child(
                row()
                    .justify_between()
                    .child(label("可见目录", 13., INK))
                    .child(
                        Button::new("add-scope")
                            .small()
                            .ghost()
                            .label("选择其他目录")
                            .icon(iconic("folder-plus"))
                            .on_click(cx.listener(|s, _, _, cx| s.pick(Pick::Grant, cx))),
                    ),
            );
        let roots = self
            .data
            .roots
            .iter()
            .chain(&self.grant_roots)
            .cloned()
            .collect::<BTreeSet<_>>();
        for (i, root) in roots.into_iter().enumerate() {
            form = form.child(
                row()
                    .gap_2()
                    .child(
                        Checkbox::new(("root", i))
                            .checked(self.grant_roots.contains(&root))
                            .on_click(cx.listener({
                                let path = root.clone();
                                move |s, value: &bool, _, cx| {
                                    if *value {
                                        s.grant_roots.insert(path.clone());
                                    } else {
                                        s.grant_roots.remove(&path);
                                    }
                                    cx.notify()
                                }
                            })),
                    )
                    .child(label(root.display().to_string(), 13., QUIET).flex_1()),
            );
        }
        let p = self.permissions;
        form.child(
            row().flex_wrap().gap_4().children(
                [
                    ("登记项目", p.register),
                    ("启动和停止", p.control),
                    ("读取日志", p.logs),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (name, value))| {
                    Checkbox::new(("perm", i))
                        .checked(value)
                        .label(name)
                        .on_click(cx.listener(move |s, on: &bool, _, cx| {
                            match i {
                                0 => s.permissions.register = *on,
                                1 => s.permissions.control = *on,
                                _ => s.permissions.logs = *on,
                            }
                            cx.notify();
                        }))
                }),
            ),
        )
        .child(body(
            "默认只能查看。日志即使已脱敏，仍可能含有敏感信息。请为每个客户端分配独立权限。",
        ))
        .child(
            row().child(
                Button::new("create-grant")
                    .label("创建接入")
                    .primary()
                    .disabled(self.grant_roots.is_empty() || !self.online)
                    .on_click(cx.listener(|s, _, _, cx| {
                        let name = s.grant_name.read(cx).value().to_string();
                        let roots = s.grant_roots.iter().cloned().collect();
                        s.rpc(
                            Request::Grant {
                                name,
                                roots,
                                permissions: s.permissions,
                            },
                            cx,
                            |s, _: peek::Grant, _| {
                                s.grant_roots.clear();
                                s.permissions = Default::default();
                                s.message = "已创建接入，请复制对应客户端配置".into();
                            },
                        )
                    })),
            ),
        )
    }

    fn test_grant(&mut self, id: String, cx: &mut Context<Self>) {
        self.message = "正在测试连接…".into();
        let check = bridge::IO.spawn(async move {
            let Ok(path) = peek::sibling("project-peek-mcp") else {
                return false;
            };
            let mut cmd = tokio::process::Command::new(path);
            #[cfg(windows)]
            cmd.creation_flags(0x08000000);
            cmd.args(["--grant", &id, "--check"])
                .kill_on_drop(true)
                .output()
                .await
                .is_ok_and(|o| o.status.success())
        });
        cx.spawn(async move |this, cx| {
            let ok = check.await.unwrap_or(false);
            let _ = this.update(cx, |s, cx| {
                s.message = if ok {
                    "连接成功，适配器已读取获准的项目列表"
                } else {
                    "无法连接，请检查接入授权和适配器路径"
                }
                .into();
                cx.notify()
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::config;
    use std::path::Path;
    #[test]
    fn config_preserves_executable_and_uses_only_grant_id() {
        for path in [
            r"C:\开发 工具\Project Peek\project-peek-mcp.exe",
            "/Applications/项目 一览.app/Contents/MacOS/project-peek-mcp",
            "/Applications/项目一览.app/Contents/MacOS/project-peek-mcp",
        ] {
            let text = config(Path::new(path), "g_id", true);
            let codex: toml::Table = toml::from_str(&text).unwrap();
            assert_eq!(
                codex["mcp_servers"]["project-peek"]["command"].as_str(),
                Some(path)
            );
            let claude: serde_json::Value =
                serde_json::from_str(&config(Path::new(path), "g_id", false)).unwrap();
            assert_eq!(claude["mcpServers"]["project-peek"]["command"], path);
            assert_eq!(
                claude["mcpServers"]["project-peek"]["args"],
                serde_json::json!(["--grant", "g_id"])
            );
        }
    }
}
