use super::*;

fn age(t: Option<u64>) -> String {
    let Some(t) = t else {
        return "从未打开".into();
    };
    let diff = peek::now().saturating_sub(t);
    match diff {
        0..=59 => "刚刚".into(),
        60..=3599 => format!("{} 分钟前", diff / 60),
        3600..=86399 => format!("{} 小时前", diff / 3600),
        _ => format!("{} 天前", diff / 86400),
    }
}

fn palette(p: &Project) -> (u32, u32, u32) {
    let colors = [
        (0x163e40, 0x246156, 0x9be6c1),
        (0x333357, 0x56547b, 0xd6c8ff),
        (0x64392c, 0xa55e41, 0xffd4a1),
        (0x213958, 0x315d82, 0xa3d6ff),
        (0x563747, 0x915260, 0xffc2c8),
        (0x354335, 0x66754d, 0xd4ec9b),
        (0x3e3c36, 0x756249, 0xffdf98),
        (0x373046, 0x634a7a, 0xf2c1fa),
    ];
    let i = p
        .name
        .bytes()
        .fold(0_usize, |i, b| i.wrapping_mul(31).wrapping_add(b as usize));
    colors[i % colors.len()]
}

fn cover(p: &Project, w: f32) -> Div {
    let h = (w * 9. / 16.).round();
    let base = div()
        .w_full()
        .h(px(h))
        .rounded_t(px(if w < 110. { 6. } else { 11. }))
        .flex_none()
        .overflow_hidden()
        .relative();
    if let Some(path) = p.cover.as_ref() {
        return base.child(img(path.clone()).object_fit(ObjectFit::Cover).size_full());
    }
    let (left, right, tint) = palette(p);
    let initial = p
        .name
        .chars()
        .next()
        .unwrap_or('P')
        .to_uppercase()
        .to_string();
    let pattern = p.name.bytes().next().unwrap_or_default() as usize % 3;
    let mut art = base.bg(linear_gradient(
        132.,
        linear_color_stop(rgb(left), 0.),
        linear_color_stop(rgb(right), 1.),
    ));
    for n in 0..9 {
        let d = h * (0.58 + n as f32 * 0.132);
        let x = match pattern {
            0 => w * 0.76,
            1 => w * 0.82,
            _ => w * 0.76 - (n as f32 * 3.),
        };
        let y = match pattern {
            0 => h * 0.8,
            1 => h * 0.5,
            _ => h * 0.05 + (n as f32 * 9.),
        };
        art = art.child(
            div()
                .absolute()
                .left(px(x - d / 2.))
                .top(px(y - d / 2.))
                .size(px(d))
                .border_1()
                .border_color(rgba((tint << 8) | 0x51))
                .rounded(px(if pattern == 1 { d * 0.18 } else { d / 2. })),
        );
    }
    if w < 110. {
        return art
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(h * 0.55))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(tint))
            .child(initial);
    }
    art.child(
        div()
            .absolute()
            .left(px(w * 0.09))
            .top(px(h * 0.09))
            .line_height(px(h * 0.62))
            .text_size(px(h * 0.53))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(tint))
            .child(initial),
    )
    .child(
        row()
            .absolute()
            .left(px(w * 0.1))
            .bottom(px(h * 0.13))
            .gap_2()
            .child(div().w(px(13.)).h(px(2.)).bg(rgb(tint)))
            .child(
                label(
                    p.stacks
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "Local".into())
                        .to_uppercase(),
                    11.,
                    tint,
                )
                .font_weight(FontWeight::SEMIBOLD),
            ),
    )
}

impl Desk {
    pub(super) fn rail(&self, cx: &mut Context<Self>) -> Div {
        let mut rail = col()
            .w(px(RAIL))
            .h_full()
            .flex_none()
            .bg(rgb(0x202a2a))
            .px_3()
            .pt_5()
            .pb_4()
            .gap_1()
            .child(
                row()
                    .h(px(42.))
                    .px_2()
                    .gap_2()
                    .mb_6()
                    .child(
                        row()
                            .size(px(31.))
                            .justify_center()
                            .rounded(px(9.))
                            .bg(rgb(MINT))
                            .child(
                                iconic("panels-top-left")
                                    .with_size(px(20.))
                                    .text_color(rgb(INK)),
                            ),
                    )
                    .child(label(peek::DISPLAY_NAME, 17., WHITE).font_weight(FontWeight::BOLD)),
            );
        for page in [
            Page::All,
            Page::Running,
            Page::Starred,
            Page::Archived,
            Page::Roots,
            Page::Settings,
        ] {
            let selected = self.page == page;
            if page == Page::Roots {
                rail = rail.child(div().flex_1())
            }
            let count = self
                .data
                .projects
                .iter()
                .filter(|p| self.in_page(p, page))
                .count();
            let fg = if selected { MINT } else { 0xc6cecd };
            rail = rail.child(
                row()
                    .id(page.title())
                    .h(px(41.))
                    .w_full()
                    .px_3()
                    .gap_3()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .bg(rgb(if selected { 0x324a43 } else { 0x202a2a }))
                    .hover(|d| d.bg(rgb(0x354340)))
                    .child(iconic(page.icon()).text_color(rgb(fg)).with_size(px(17.)))
                    .child(
                        label(page.title(), 14., fg)
                            .flex_1()
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .when(!matches!(page, Page::Settings | Page::Roots), |d| {
                        d.child(label(
                            count.to_string(),
                            12.,
                            if selected { MINT } else { 0x9daba9 },
                        ))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.navigate(page, cx))),
            );
        }
        rail.child(
            row()
                .border_t_1()
                .border_color(rgb(0x394342))
                .mt_2()
                .pt_4()
                .px_3()
                .gap_2()
                .child(div().size(px(7.)).rounded_full().bg(rgb(if self.online {
                    MINT
                } else {
                    0xffb868
                })))
                .child(label(
                    if self.demo {
                        "演示模式"
                    } else if self.online {
                        "后台已连接"
                    } else {
                        "正在重新连接"
                    },
                    12.,
                    0xb5c2bf,
                )),
        )
    }
    pub(super) fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        row()
            .w_full()
            .px(px(GUTTER))
            .gap_3()
            .h(px(74.))
            .flex_none()
            .child(
                div().flex_1().min_w_0().max_w(px(522.)).child(
                    Input::new(&self.search)
                        .cleanable(true)
                        .prefix(iconic("search").text_color(rgb(QUIET)))
                        .suffix(label(
                            if cfg!(windows) { "Ctrl K" } else { "⌘ K" },
                            12.,
                            QUIET,
                        )),
                ),
            )
            .child(div().flex_1().min_w_0())
            .child(row().bg(rgb(0xe6eceb)).rounded(px(8.)).p(px(3.)).children(
                [false, true].into_iter().map(|list| {
                    ghost(
                        if list { "list" } else { "grid" },
                        if list { "list" } else { "layout-grid" },
                        if list { "列表视图" } else { "卡片视图" },
                    )
                    .small()
                    .when(self.list == list, |b| b.bg(rgb(WHITE)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.list = list;
                        cx.notify()
                    }))
                }),
            ))
            .child(
                Button::new("add")
                    .primary()
                    .icon(iconic("plus"))
                    .label("添加项目")
                    .disabled(!self.online || self.demo)
                    .on_click(cx.listener(|s, _, _, cx| s.select_directories(false, cx))),
            )
    }

    pub(super) fn library(&self, w: f32, cx: &mut Context<Self>) -> Div {
        let stacks = self
            .data
            .projects
            .iter()
            .flat_map(|p| p.stacks.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>();
        let mut choices = vec![("全部技术栈".into(), None, self.stack.is_none())];
        choices.extend(stacks.into_iter().map(|name| {
            let selected = self.stack.as_ref() == Some(&name);
            (name.clone(), Some(name), selected)
        }));
        let mut states = vec![("全部状态".into(), None, self.filter_state.is_none())];
        states.extend(
            [
                State::Ready,
                State::Starting,
                State::Stopped,
                State::Failed,
                State::Partial,
                State::External,
            ]
            .into_iter()
            .map(|state| {
                (
                    state.label().to_owned(),
                    Some(state),
                    self.filter_state == Some(state),
                )
            }),
        );
        let count = self.matches.len();
        let cols = self.cols;
        let root = col()
            .w_full()
            .px(px(GUTTER))
            .flex_1()
            .min_h_0()
            .gap_4()
            .overflow_hidden()
            .child(
                row()
                    .justify_between()
                    .h(px(38.))
                    .flex_none()
                    .child(
                        row()
                            .gap_3()
                            .child(
                                label(self.page.title(), 23., INK)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(label(format!("{count}"), 14., QUIET)),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(menu(
                                Button::new("state")
                                    .ghost()
                                    .small()
                                    .label(self.filter_state.map_or("状态", State::label))
                                    .icon(iconic("activity")),
                                states,
                                cx,
                                |s, v, _, cx| {
                                    s.filter_state = v;
                                    s.refilter(cx)
                                },
                            ))
                            .child(menu(
                                Button::new("stack")
                                    .ghost()
                                    .small()
                                    .icon(iconic("list-filter"))
                                    .label(self.stack.clone().unwrap_or_else(|| "技术栈".into())),
                                choices,
                                cx,
                                |s, v, _, cx| {
                                    s.stack = v;
                                    s.refilter(cx)
                                },
                            ))
                            .child(menu(
                                Button::new("sort")
                                    .ghost()
                                    .small()
                                    .icon(iconic("arrow-down-up"))
                                    .label(self.sort.title()),
                                [Sort::Recent, Sort::Name, Sort::Running]
                                    .into_iter()
                                    .map(|v| (v.title().into(), v, v == self.sort))
                                    .collect(),
                                cx,
                                |s, v, _, cx| {
                                    s.sort = v;
                                    s.refilter(cx)
                                },
                            )),
                    ),
            );
        if count == 0 {
            return root.child(
                col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .flex_1()
                    .child(
                        iconic("folder-search")
                            .with_size(px(44.))
                            .text_color(rgb(PINE)),
                    )
                    .child(label(
                        if self.data.projects.is_empty() {
                            "把开发目录添加到项目一览"
                        } else {
                            "没有匹配的项目"
                        },
                        19.,
                        INK,
                    ))
                    .child(label(
                        if self.data.projects.is_empty() {
                            "只读扫描项目清单和 README，不运行脚本或安装依赖。"
                        } else {
                            "试试项目用途、路径或其他关键词。"
                        },
                        14.,
                        QUIET,
                    ))
                    .when(self.data.projects.is_empty(), |d| {
                        d.child(
                            Button::new("onboarding")
                                .primary()
                                .icon(iconic("folder-plus"))
                                .label("选择开发目录")
                                .disabled(!self.online || self.demo)
                                .on_click(
                                    cx.listener(|s, _, _, cx| s.select_directories(true, cx)),
                                ),
                        )
                    }),
            );
        }
        root.child(
            uniform_list(
                "library",
                count.div_ceil(cols),
                cx.processor(move |s, r: Range<usize>, _, cx| {
                    r.map(|i| {
                        let mut line = row()
                            .w_full()
                            .items_start()
                            .gap(px(GAP))
                            .pb(px(if s.list { 7. } else { GAP }));
                        for &idx in s.matches.iter().skip(i * cols).take(cols) {
                            let p = &s.data.projects[idx];
                            line = line.child(s.project_card(p, idx, w, cx));
                        }
                        line
                    })
                    .collect()
                }),
            )
            .track_scroll(&self.scroll)
            .w_full()
            .flex_1()
            .min_h_0(),
        )
    }

    fn project_card(
        &self,
        p: &Project,
        idx: usize,
        w: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let run = self.run(p);
        let state = run.map(|r| r.state).unwrap_or_default();
        let configured = !p.profiles.is_empty()
            && (p.manual_profiles || !p.hints.iter().any(|h| h.contains("冲突")));
        let is_web = p
            .profiles
            .first()
            .is_some_and(|profile| profile.entry.is_some());
        let (state_text, color, action) = match state {
            State::Ready => (
                "就绪",
                PINE,
                if run.is_some_and(|r| r.url.is_some()) {
                    "访问"
                } else {
                    "查看日志"
                },
            ),
            State::Waiting | State::Starting => ("启动中", 0x9b642a, "取消"),
            State::Stopping => ("停止中", QUIET, "停止中"),
            State::Failed if p.missing => ("路径失效", 0xb64f3a, "重新定位"),
            State::Failed | State::Partial => (state.label(), 0xb64f3a, "查看原因"),
            State::External => ("外部运行", 0x4260a3, "访问"),
            _ if p.missing => ("路径失效", 0xb64f3a, "重新定位"),
            _ if !configured => ("未配置", QUIET, "配置启动"),
            _ => ("已停止", QUIET, if is_web { "启动并访问" } else { "启动" }),
        };
        let port = run
            .and_then(|r| r.url.as_ref())
            .and_then(|s| s.rsplit_once(':'))
            .and_then(|(_, p)| p.split('/').next());
        let state_tag = row()
            .gap_2()
            .min_w_0()
            .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
            .child(label(
                if let Some(port) = port {
                    format!("{state_text} · {port}")
                } else {
                    state_text.to_string()
                },
                12.,
                color,
            ));
        let name = if self.duplicate.contains(&p.name) {
            format!(
                "{}  ·  {}",
                p.name,
                p.path
                    .parent()
                    .and_then(|p| p.file_name())
                    .unwrap_or_default()
                    .to_string_lossy()
            )
        } else {
            p.name.clone()
        };
        let id = p.project_id.clone();
        let star = ghost(
            ("star", idx),
            "star",
            if p.favorite { "取消收藏" } else { "收藏" },
        )
        .small()
        .text_color(rgb(if p.favorite { 0xc08217 } else { 0x91a09e }))
        .on_click(cx.listener(move |s, _, _, cx| {
            cx.stop_propagation();
            s.favorite(id.clone(), cx)
        }));
        let id = p.project_id.clone();
        let primary = Button::new(("primary", idx))
            .small()
            .label(action)
            .disabled(!self.online || state == State::Stopping)
            .when(state == State::Ready, |b| {
                b.primary().icon(iconic("arrow-up-right"))
            })
            .on_click(cx.listener(move |s, _, window, cx| {
                cx.stop_propagation();
                s.perform(id.clone(), window, cx)
            }));
        let summary = if p.summary().is_empty() {
            p.path.display().to_string()
        } else {
            p.summary().to_owned()
        };
        let title = label(name, 16., INK)
            .font_weight(FontWeight::SEMIBOLD)
            .min_w_0()
            .flex_1();
        let desc = label(summary, 13., QUIET).min_w_0();
        let id = p.project_id.clone();
        let card = div()
            .id(("project", idx))
            .w(px(w))
            .flex_none()
            .rounded(px(12.))
            .bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(RULE))
            .overflow_hidden()
            .cursor_pointer()
            .hover(|d| d.border_color(rgb(0x87b7a8)))
            .on_click(cx.listener(move |s, _, window, cx| s.details(id.clone(), window, cx)));
        let time = label(age(p.last_opened), 12., QUIET);
        let stack = label(
            p.stacks
                .iter()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join(" · "),
            12.,
            PINE,
        )
        .min_w_0()
        .truncate();
        if self.list {
            card.child(
                row()
                    .h(px(76.))
                    .px_3()
                    .gap_3()
                    .child(
                        div()
                            .w(px(85.))
                            .rounded_md()
                            .overflow_hidden()
                            .child(cover(p, 85.)),
                    )
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .child(row().child(title))
                            .child(desc),
                    )
                    .when(w > 850., |d| d.child(stack.w(px(135.))))
                    .when(w > 750., |d| d.child(time.w(px(79.))))
                    .child(state_tag.w(px(106.)))
                    .child(star)
                    .child(primary),
            )
            .into_any_element()
        } else {
            card.child(cover(p, w - 2.))
                .child(
                    col()
                        .px(px(15.))
                        .pt(px(10.))
                        .pb(px(13.))
                        .gap(px(4.))
                        .child(row().gap_2().h(px(26.)).child(title).child(star))
                        .child(desc.h(px(21.)))
                        .child(
                            row()
                                .justify_between()
                                .gap_2()
                                .h(px(21.))
                                .child(stack)
                                .child(time.flex_none()),
                        )
                        .child(
                            row()
                                .justify_between()
                                .mt_2()
                                .border_t_1()
                                .border_color(rgb(0xeef1f0))
                                .pt(px(10.))
                                .child(state_tag)
                                .child(primary),
                        ),
                )
                .into_any_element()
        }
    }
    pub(super) fn footer(&self, cx: &mut Context<Self>) -> Div {
        let scan = &self.data.scan;
        let status = if scan.running {
            format!(
                "已检查 {} 个目录，发现 {} 个项目",
                scan.examined, scan.found
            )
        } else if scan.finished_at.is_some() {
            format!("上次扫描 · {}", age(scan.finished_at))
        } else {
            "尚未扫描目录".into()
        };
        row()
            .h(px(44.))
            .flex_none()
            .w_full()
            .px(px(GUTTER))
            .border_t_1()
            .border_color(rgb(RULE))
            .bg(rgb(WHITE))
            .gap_3()
            .child(label(status, 12., QUIET))
            .when(!scan.skipped.is_empty(), |d| {
                d.child(
                    Button::new("skipped")
                        .small()
                        .ghost()
                        .label(format!("跳过 {}", scan.skipped.len()))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.show_skips = true;
                            s.navigate(Page::Roots, cx)
                        })),
                )
            })
            .child(
                label(
                    self.message.clone(),
                    12.,
                    if self.message == self.last_error {
                        0xa44029
                    } else {
                        PINE
                    },
                )
                .flex_1(),
            )
            .child(
                Button::new("rescan")
                    .ghost()
                    .small()
                    .icon(iconic("refresh-cw"))
                    .label("重新扫描")
                    .disabled(scan.running || !self.online || self.demo)
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.data.roots.is_empty()
                            && !s.data.projects.iter().any(|p| p.standalone && !p.ignored)
                        {
                            s.select_directories(true, cx)
                        } else {
                            s.send(Request::Scan { roots: vec![] }, "", cx)
                        }
                    })),
            )
    }
}
