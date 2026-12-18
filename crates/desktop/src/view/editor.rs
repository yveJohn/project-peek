use super::*;
use peek::{CommandSpec, Profile, Readiness, Service};
use std::collections::BTreeMap;

type Field = Entity<InputState>;
fn value(field: &Field, cx: &App) -> String {
    field.read(cx).value().trim().to_string()
}
fn field(title: &str, input: &Field) -> Div {
    col()
        .gap_1()
        .min_w_0()
        .flex_1()
        .child(label(title.to_owned(), 12., QUIET))
        .child(Input::new(input))
}
fn template(name: &str, program: &str, args: Vec<String>) -> Service {
    Service {
        name: name.into(),
        program: program.into(),
        args,
        cwd: ".".into(),
        depends_on: vec![],
        env: BTreeMap::new(),
        ready: Readiness::Http {
            port: None,
            path: "/".into(),
            status: None,
            https: false,
        },
        timeout_secs: 60,
        stop: None,
        macos: None,
        windows: None,
    }
}
fn initial(p: &Project) -> Profile {
    let has = |stack: &str| p.stacks.iter().any(|s| s == stack);
    let (program, args) = if has("Compose") {
        ("docker", vec!["compose", "up"])
    } else if has("Go") {
        ("go", vec!["run", "./cmd/api"])
    } else if has("Rust") {
        ("cargo", vec!["run"])
    } else if has("Python") {
        (
            if cfg!(windows) { "python" } else { "python3" },
            vec!["main.py"],
        )
    } else if has("PHP") {
        ("php", vec!["-S", "127.0.0.1:8080"])
    } else if has("Node.js") {
        ("npm", vec!["run", "dev"])
    } else {
        ("", vec![])
    };
    let mut s = template("web", program, args.into_iter().map(String::from).collect());
    if has("Compose") {
        s.ready = Readiness::Alive;
        s.name = "compose".into();
    }
    Profile {
        name: "dev".into(),
        entry: (!has("Compose")).then(|| "web".into()),
        services: vec![s],
    }
}

#[derive(Clone, Copy)]
enum Change {
    Profile(usize),
    Service(usize),
    AddProfile,
    RemoveProfile,
    AddService,
    RemoveService,
    Advanced,
    Form,
}

pub(super) struct PlanEditor {
    profiles: Vec<Profile>,
    pi: usize,
    si: usize,
    profile: Field,
    name: Field,
    pub(super) program: Field,
    args: Field,
    cwd: Field,
    deps: Field,
    env: Field,
    port: Field,
    path: Field,
    status: Field,
    timeout: Field,
    stop: Field,
    stop_args: Field,
    http: bool,
    https: bool,
    entry: bool,
    advanced: Option<Entity<TextareaState>>,
}
impl PlanEditor {
    pub(super) fn port_issue(
        p: &Project,
        name: &str,
        service: &str,
        window: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Self {
        let Some(pi) = p.profiles.iter().position(|profile| profile.name == name) else {
            return Self::new(p, name, window, cx);
        };
        let si = p.profiles[pi]
            .services
            .iter()
            .position(|step| step.name == service)
            .unwrap_or(0);
        let editor = Self::load(p.profiles.clone(), pi, si, window, cx);
        editor.port.update(cx, |state, cx| state.focus(window, cx));
        editor
    }

    pub(super) fn new(
        p: &Project,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Self {
        let profiles = if p.profiles.is_empty() {
            vec![initial(p)]
        } else {
            p.profiles.clone()
        };
        let pi = profiles.iter().position(|v| v.name == name).unwrap_or(0);
        Self::load(profiles, pi, 0, window, cx)
    }
    fn load(
        mut profiles: Vec<Profile>,
        pi: usize,
        si: usize,
        window: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Self {
        if profiles[pi].services.is_empty() {
            profiles[pi].services.push(template("web", "", vec![]))
        }
        let p = &profiles[pi];
        let s = &p.services[si];
        let (http, https, port, path, status) = match &s.ready {
            Readiness::Alive => (false, false, None, "/", None),
            Readiness::Http {
                port,
                path,
                status,
                https,
            } => (true, *https, *port, path.as_str(), *status),
        };
        let field = |ph: &str, text: &str, window: &mut Window, cx: &mut Context<Desk>| {
            input(window, cx, ph, text)
        };
        let data = |args: &[String]| serde_json::to_string(args).unwrap_or_default();
        let stop = s.stop.clone().unwrap_or_default();
        Self {
            profile: field("dev", &p.name, window, cx),
            name: field("web", &s.name, window, cx),
            program: field("程序名称或绝对路径", &s.program, window, cx),
            args: field(r#"["run","dev"]"#, &data(&s.args), window, cx),
            cwd: field(".", &s.cwd.display().to_string(), window, cx),
            deps: field("例如 api, db", &s.depends_on.join(", "), window, cx),
            env: field(
                "KEY=env:SOURCE",
                &s.env
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                window,
                cx,
            ),
            port: field(
                "自动识别",
                &port.map(|n| n.to_string()).unwrap_or_default(),
                window,
                cx,
            ),
            path: field("/health", path, window, cx),
            status: field(
                "2xx 或 3xx",
                &status.map(|n| n.to_string()).unwrap_or_default(),
                window,
                cx,
            ),
            timeout: field("60", &s.timeout_secs.to_string(), window, cx),
            stop: field("可选，默认停止托管进程树", &stop.program, window, cx),
            stop_args: field("[]", &data(&stop.args), window, cx),
            http,
            https,
            entry: p.entry.as_ref() == Some(&s.name),
            advanced: None,
            pi,
            si,
            profiles,
        }
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        [
            &self.profile,
            &self.name,
            &self.program,
            &self.args,
            &self.cwd,
            &self.deps,
            &self.env,
            &self.port,
            &self.path,
            &self.status,
            &self.timeout,
            &self.stop,
            &self.stop_args,
        ]
        .into_iter()
        .any(|e| e.read(cx).is_composing())
            || self
                .advanced
                .as_ref()
                .is_some_and(|e| e.read(cx).is_composing())
    }
    fn collect(&self, cx: &App) -> std::result::Result<Vec<Profile>, String> {
        if let Some(text) = &self.advanced {
            let profiles: Vec<Profile> = serde_json::from_str(&text.read(cx).value())
                .map_err(|e| format!("配置格式错误 · {e}"))?;
            if profiles.iter().any(|p| p.services.is_empty()) {
                return Err("每个方案至少需要一个服务".into());
            }
            return Ok(profiles);
        }
        let mut profiles = self.profiles.clone();
        let p = &mut profiles[self.pi];
        p.name = value(&self.profile, cx);
        let s = &mut p.services[self.si];
        let old = std::mem::replace(&mut s.name, value(&self.name, cx));
        let new = s.name.clone();
        s.program = value(&self.program, cx);
        let array = |input: &Field| -> std::result::Result<Vec<String>, String> {
            let text = value(input, cx);
            if text.is_empty() {
                Ok(vec![])
            } else {
                serde_json::from_str(&text)
                    .map_err(|_| r#"参数应是字符串数组，例如 ["run", "dev"]"#.into())
            }
        };
        s.args = array(&self.args)?;
        s.cwd = value(&self.cwd, cx).into();
        s.depends_on = value(&self.deps, cx)
            .split([',', '，'])
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .collect();
        s.timeout_secs = value(&self.timeout, cx)
            .parse()
            .map_err(|_| "超时需要填写秒数")?;
        let number = |field: &Field| -> std::result::Result<Option<u16>, String> {
            let text = value(field, cx);
            if text.is_empty() {
                Ok(None)
            } else {
                Ok(Some(text.parse().map_err(|_| "端口与状态码需要填写数字")?))
            }
        };
        s.ready = if self.http {
            Readiness::Http {
                port: number(&self.port)?,
                status: number(&self.status)?,
                path: value(&self.path, cx),
                https: self.https,
            }
        } else {
            Readiness::Alive
        };
        s.env.clear();
        for pair in value(&self.env, cx)
            .split([',', '，'])
            .filter(|s| !s.trim().is_empty())
        {
            let Some((key, reference)) = pair.split_once('=') else {
                return Err("请按 KEY=env:SOURCE 填写环境变量引用".into());
            };
            s.env
                .insert(key.trim().to_owned(), reference.trim().to_owned());
        }
        let stop = value(&self.stop, cx);
        s.stop = if stop.is_empty() {
            None
        } else {
            Some(CommandSpec {
                program: stop,
                args: array(&self.stop_args)?,
            })
        };
        if self.http && self.entry {
            p.entry = Some(new.clone())
        } else if p.entry.as_ref() == Some(&old) {
            p.entry = None
        }
        if new != old {
            for other in &mut p.services {
                for d in &mut other.depends_on {
                    if d == &old {
                        d.clone_from(&new)
                    }
                }
            }
        }
        Ok(profiles)
    }
}

impl Desk {
    fn change_editor(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let mut profiles = match editor.collect(cx) {
            Ok(profiles) => profiles,
            Err(e) => {
                self.message = e;
                cx.notify();
                return;
            }
        };
        let (mut pi, mut si) = (editor.pi, editor.si);
        match change {
            Change::Profile(index) => {
                pi = index;
                si = 0
            }
            Change::Service(index) => si = index,
            Change::AddProfile => {
                let mut new = profiles[pi].clone();
                pi = profiles.len();
                si = 0;
                new.name = if profiles.iter().any(|p| p.name == "preview") {
                    format!("profile-{}", pi + 1)
                } else {
                    "preview".into()
                };
                profiles.push(new)
            }
            Change::RemoveProfile => {
                if profiles.len() == 1 {
                    return;
                }
                profiles.remove(pi);
                pi = 0;
                si = 0;
            }
            Change::AddService => {
                si = profiles[pi].services.len();
                let name = if profiles[pi].services.iter().any(|s| s.name == "api") {
                    format!("service-{}", si + 1)
                } else {
                    "api".into()
                };
                profiles[pi].services.push(template(&name, "", vec![]));
            }
            Change::RemoveService => {
                if profiles[pi].services.len() == 1 {
                    return;
                }
                let old = profiles[pi].services.remove(si);
                if profiles[pi].entry.as_ref() == Some(&old.name) {
                    profiles[pi].entry = None
                }
                for s in &mut profiles[pi].services {
                    s.depends_on.retain(|n| n != &old.name)
                }
                si = 0;
            }
            Change::Advanced => {
                let text = serde_json::to_string_pretty(&profiles).unwrap_or_default();
                self.editor.as_mut().unwrap().advanced = Some(area(window, cx, "[]", &text, 22));
                cx.notify();
                return;
            }
            Change::Form => {
                if profiles.is_empty() {
                    self.message = "请至少保留一个方案，或直接保存空数组清空配置".into();
                    cx.notify();
                    return;
                }
                pi = pi.min(profiles.len() - 1);
                si = 0;
            }
        }
        self.editor = Some(PlanEditor::load(profiles, pi, si, window, cx));
        self.message.clear();
        cx.notify();
    }

    fn save_config(&mut self, cx: &mut Context<Self>) {
        let (Some(project_id), Some(editor)) = (self.selection.clone(), self.editor.as_ref())
        else {
            return;
        };
        let pi = editor.pi;
        let profiles = match editor.collect(cx) {
            Ok(v) => v,
            Err(e) => {
                self.message = e;
                cx.notify();
                return;
            }
        };
        self.rpc(
            Request::SaveProfiles {
                project_id,
                profiles,
            },
            cx,
            move |s, updated: Project, cx| {
                if s.selection.as_ref() != Some(&updated.project_id) {
                    return;
                }
                s.message = "启动配置已保存，请核对实际命令".into();
                s.profile_name = updated
                    .profiles
                    .get(pi)
                    .or(updated.profiles.first())
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                s.tab = Tab::Plan;
                s.editor = None;
                if !s.profile_name.is_empty() {
                    s.check_plan(updated.project_id, s.profile_name.clone(), false, cx);
                }
            },
        );
    }

    pub(super) fn edit_panel(&self, cx: &mut Context<Self>) -> Div {
        let Some(e) = &self.editor else {
            return col().child(body("请选择一个方案"));
        };
        let button =
            |id: &'static str, title: &'static str, change: Change| {
                Button::new(id).small().ghost().label(title).on_click(
                    cx.listener(move |s, _, window, cx| s.change_editor(change, window, cx)),
                )
            };
        let save = Button::new("save-plan")
            .primary()
            .label("保存启动配置")
            .disabled(!self.online || self.demo)
            .on_click(cx.listener(|s, _, _, cx| s.save_config(cx)));
        let panel = col().w_full().gap_3();
        if let Some(text) = &e.advanced {
            return panel.child(row().justify_between().child(heading("完整配置 · JSON")).child(button("form","返回表单",Change::Form)))
                .child(body("可使用 macos 和 windows 字段覆盖程序与参数。格式与 stop 相同，保存空数组可清空全部方案。"))
                .child(Textarea::new(text).h(px(418.))).child(save);
        }
        let profiles = e
            .profiles
            .iter()
            .enumerate()
            .map(|(i, p)| (p.name.clone(), Change::Profile(i), i == e.pi))
            .collect();
        let current = &e.profiles[e.pi];
        let services = current
            .services
            .iter()
            .enumerate()
            .map(|(i, s)| (s.name.clone(), Change::Service(i), i == e.si))
            .collect();
        let overrides = if cfg!(windows) {
            &current.services[e.si].windows
        } else {
            &current.services[e.si].macos
        };
        let mut panel = panel
            .child(
                row()
                    .gap_2()
                    .child(menu(
                        Button::new("choose-profile")
                            .small()
                            .icon(iconic("chevron-down"))
                            .label(current.name.clone()),
                        profiles,
                        cx,
                        Self::change_editor,
                    ))
                    .child(button("add-profile", "复制为新方案", Change::AddProfile))
                    .when(e.profiles.len() > 1, |d| {
                        d.child(button("remove-profile", "删除方案", Change::RemoveProfile))
                    })
                    .child(div().flex_1())
                    .child(button("advanced", "完整配置", Change::Advanced)),
            )
            .child(field("方案名称", &e.profile))
            .child(
                row()
                    .gap_2()
                    .child(menu(
                        Button::new("choose-service")
                            .small()
                            .icon(iconic("chevron-down"))
                            .label(current.services[e.si].name.clone()),
                        services,
                        cx,
                        Self::change_editor,
                    ))
                    .child(button("add-service", "添加服务", Change::AddService))
                    .when(current.services.len() > 1, |d| {
                        d.child(button("remove-service", "删除服务", Change::RemoveService))
                    }),
            )
            .child(
                row()
                    .gap_3()
                    .child(field("服务名称", &e.name))
                    .child(field("工作目录 · 相对项目路径", &e.cwd)),
            )
            .child(
                row()
                    .gap_2()
                    .items_end()
                    .child(field("程序", &e.program))
                    .child(
                        ghost("browse-program", "folder-open", "选择可执行文件")
                            .on_click(cx.listener(|s, _, _, cx| s.pick(Pick::Program, cx))),
                    ),
            )
            .child(field("参数 · JSON 字符串数组", &e.args))
            .when(overrides.is_some(), |d| {
                d.child(body("当前系统有专用程序覆盖，请在完整配置中编辑。"))
            })
            .child(
                row()
                    .gap_3()
                    .child(field("先等待哪些服务就绪", &e.deps))
                    .child(field("超时 · 秒", &e.timeout)),
            )
            .child(
                Checkbox::new("is-http")
                    .checked(e.http)
                    .label("使用 HTTP 就绪探测")
                    .on_click(cx.listener(|s, on: &bool, _, cx| {
                        if let Some(e) = &mut s.editor {
                            e.http = *on;
                        }
                        cx.notify()
                    })),
            );
        if e.http {
            panel=panel.child(row().gap_2().child(field("监听端口",&e.port)).child(field("探测路径",&e.path)).child(field("预期状态码",&e.status)))
                .child(row().gap_4().child(Checkbox::new("https").label("HTTPS").checked(e.https).on_click(cx.listener(|s,on:&bool,_,cx|{
                    if let Some(e)=&mut s.editor{e.https = *on}cx.notify()
                }))).child(Checkbox::new("entry").label("作为默认访问入口").checked(e.entry).on_click(cx.listener(|s,on:&bool,_,cx|{
                    if let Some(e)=&mut s.editor{e.entry = *on}cx.notify()
                }))))
                .child(body("这里的端口用于核验，修改服务实际监听端口时需同步调整程序参数。留空会自动识别。"));
        } else {
            panel = panel.child(body("仅检查进程存活，不会打开浏览器。"))
        }
        panel
            .child(field("环境变量引用 · 多项用逗号分隔", &e.env))
            .child(body(
                "可用 KEY=env:SOURCE 或 KEY=keychain:名称。请勿粘贴密钥值。",
            ))
            .child(
                row()
                    .gap_3()
                    .child(field("停止程序", &e.stop))
                    .child(field("停止参数", &e.stop_args)),
            )
            .child(save)
    }
}
