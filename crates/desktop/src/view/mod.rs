mod bridge;
mod covers;
mod detail;
mod editor;
mod home;
mod settings;
use editor::PlanEditor;
use gpui_kit::{
    base::SelectableText,
    component::{
        WindowExt,
        checkbox::Checkbox,
        input::{Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
};
use peek::{Patch, Request, Review};
use std::{collections::BTreeSet, path::PathBuf};
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Overview,
    Plan,
    Edit,
    Logs,
}
#[derive(Clone, Copy)]
enum Pick {
    Cover,
    Relocate,
    Program,
    Grant,
}
fn input(
    window: &mut Window,
    cx: &mut Context<Desk>,
    placeholder: &str,
    value: &str,
) -> Entity<InputState> {
    let text = value.to_owned();
    let hint = placeholder.to_owned();
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(hint)
            .default_value(text)
    })
}
fn area(
    window: &mut Window,
    cx: &mut Context<Desk>,
    placeholder: &str,
    value: &str,
    rows: usize,
) -> Entity<TextareaState> {
    cx.new(|cx| {
        TextareaState::new(window, cx)
            .rows(rows)
            .placeholder(placeholder.to_owned())
            .default_value(value.to_owned())
    })
}
fn body(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(rgb(QUIET))
        .child(text.into())
}

fn confirm(
    window: &mut Window,
    cx: &mut Context<Desk>,
    title: &'static str,
    description: String,
    button: &'static str,
    action: impl Fn(&mut Desk, &mut Context<Desk>) + 'static,
) {
    let handle = cx.weak_entity();
    let action = std::rc::Rc::new(action);
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let handle = handle.clone();
        let action = action.clone();
        dialog
            .confirm()
            .centered()
            .title(title)
            .description(body(description.clone()))
            .ok_text(button)
            .cancel_text("取消")
            .on_ok(move |_, _, cx| {
                let _ = handle.update(cx, |s, cx| action(s, cx));
                true
            })
    });
}
fn heading(title: impl Into<SharedString>) -> Div {
    label(title, 15., INK)
        .font_weight(FontWeight::SEMIBOLD)
        .flex_none()
}
fn surface() -> Div {
    col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(rgb(RULE))
        .bg(rgb(WHITE))
        .flex_none()
}
fn copy(text: impl Into<String>, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()))
}

use super::{FindProjects, demo, peek};
use gpui_kit::{
    component::{
        Disableable, Icon, Sizable,
        button::*,
        input::{Input, InputEvent, InputState},
    },
    *,
};
use peek::{Project, Run, Snapshot, State};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

const PAPER: u32 = 0xf6f8f8;
const INK: u32 = 0x202b2b;
const QUIET: u32 = 0x687574;
const RULE: u32 = 0xe0e6e5;
const MINT: u32 = 0x83e4bc;
const PINE: u32 = 0x12684f;
const WHITE: u32 = 0xffffff;
const RAIL: f32 = 192.;
const GUTTER: f32 = 24.;
const GAP: f32 = 16.;

fn row() -> Div {
    div().flex().flex_row().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn label(s: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .truncate()
        .child(s.into())
}
fn iconic(name: &str) -> Icon {
    Icon::default()
        .path(format!("icons/{name}.svg"))
        .with_size(px(16.))
}
fn ghost(id: impl Into<ElementId>, icon: &str, title: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .icon(iconic(icon))
        .tooltip(title)
        .accessibility_label(title)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    All,
    Running,
    Starred,
    Archived,
    Roots,
    Settings,
}
impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::All => "全部项目",
            Self::Running => "运行中",
            Self::Starred => "收藏",
            Self::Archived => "归档",
            Self::Roots => "扫描目录",
            Self::Settings => "设置",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Self::All => "layout-grid",
            Self::Running => "activity",
            Self::Starred => "star",
            Self::Archived => "archive",
            Self::Roots => "folder-search",
            Self::Settings => "settings",
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Recent,
    Name,
    Running,
}
impl Sort {
    fn title(self) -> &'static str {
        match self {
            Self::Recent => "最近打开",
            Self::Name => "项目名称",
            Self::Running => "运行优先",
        }
    }
}

pub(super) struct Desk {
    pub(super) focus: FocusHandle,
    demo: bool,
    online: bool,
    data: Snapshot,
    covers: Entity<covers::Covers>,
    search: Entity<InputState>,
    page: Page,
    list: bool,
    sort: Sort,
    stack: Option<String>,
    selection: Option<String>,
    scroll: UniformListScrollHandle,
    cols: usize,
    matches: Vec<usize>,
    runs: HashMap<String, usize>,
    duplicate: HashSet<String>,
    log_scroll: UniformListScrollHandle,
    logs: Vec<String>,
    follow: bool,
    message: String,
    last_error: String,
    grant_name: Entity<InputState>,
    grant_roots: BTreeSet<PathBuf>,
    permissions: peek::Permissions,
    pending_open: HashSet<String>,
    pending_starts: HashSet<(String, String)>,
    port_conflict: Option<(String, String, String)>,
    reveal: Option<String>,
    pending_program: Option<PathBuf>,
    pending_review: Option<(String, String, Review)>,
    review: Option<Review>,
    tab: Tab,
    profile_name: String,
    editor: Option<PlanEditor>,
    note: Entity<TextareaState>,
    tags: Entity<InputState>,
    log_search: Entity<InputState>,
    log_indices: Vec<usize>,
    log_service: String,
    log_busy: bool,
    show_skips: bool,
    filter_state: Option<State>,
}

impl Desk {
    pub(super) fn new(demo: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索项目、用途、路径或技术栈"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.refilter(cx)
            }
        })
        .detach();
        let log_search = input(window, cx, "搜索日志", "");
        cx.subscribe(&log_search, |s, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                s.filter_logs(cx);
                cx.notify()
            }
        })
        .detach();
        let mut desk = Self {
            focus: cx.focus_handle(),
            demo,
            online: demo,
            covers: covers::Covers::new(cx),
            data: if demo {
                demo::snapshot()
            } else {
                Snapshot::default()
            },
            search,
            page: Page::All,
            list: false,
            sort: Sort::Recent,
            stack: None,
            selection: None,
            scroll: UniformListScrollHandle::new(),
            cols: 1,
            matches: vec![],
            runs: HashMap::new(),
            duplicate: HashSet::new(),
            log_scroll: UniformListScrollHandle::new(),
            logs: vec![],
            follow: true,
            message: String::new(),
            last_error: String::new(),
            grant_name: input(window, cx, "例如 Codex、Claude Code", ""),
            grant_roots: BTreeSet::new(),
            permissions: Default::default(),
            pending_open: HashSet::new(),
            pending_starts: HashSet::new(),
            port_conflict: None,
            reveal: None,
            pending_program: None,
            pending_review: None,
            review: None,
            tab: Tab::Overview,
            profile_name: String::new(),
            editor: None,
            note: area(window, cx, "写下项目用途，方便下次查找", "", 3),
            tags: input(window, cx, "多个标签用逗号分隔", ""),
            log_search,
            log_indices: vec![],
            log_service: String::new(),
            log_busy: false,
            show_skips: false,
            filter_state: None,
        };
        desk.connect(cx);
        desk.refresh(cx);
        desk
    }
    fn project(&self, id: &str) -> Option<&Project> {
        self.data.projects.iter().find(|p| p.project_id == id)
    }
    fn selected_run(&self) -> Option<&Run> {
        let id = self.selection.as_ref()?;
        self.data
            .runs
            .iter()
            .find(|r| r.project_id == *id && r.profile == self.profile_name)
    }
    fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.selection = None;
        self.stack = None;
        self.filter_state = None;
        self.message.clear();
        self.refilter(cx);
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.runs.clear();
        let mut names = HashSet::new();
        self.duplicate.clear();
        for p in &self.data.projects {
            if !p.ignored && !names.insert(&p.name) {
                self.duplicate.insert(p.name.clone());
            }
        }
        for (i, run) in self.data.runs.iter().enumerate() {
            self.runs
                .entry(run.project_id.clone())
                .and_modify(|old| {
                    let prev = &self.data.runs[*old];
                    let priority =
                        |r: &Run| (r.state.active(), r.state == State::External, r.started_at);
                    if priority(run) > priority(prev) {
                        *old = i
                    }
                })
                .or_insert(i);
        }
        // If an automatic plan disappeared, keep its running instance selected
        // until it stops. Then pick a valid plan without discarding a draft.
        if !self.demo
            && self.tab != Tab::Edit
            && let Some(id) = self.selection.clone()
            && let Some(p) = self.project(&id)
            && !p.profiles.iter().any(|v| v.name == self.profile_name)
            && !self
                .selected_run()
                .is_some_and(|r| r.state.active() || r.state == State::External)
            && (!p.profiles.is_empty() || !self.profile_name.is_empty())
        {
            self.profile_name = p
                .profiles
                .first()
                .map(|v| v.name.clone())
                .unwrap_or_default();
            self.editor = None;
            self.review = None;
            self.log_service.clear();
            self.logs.clear();
            self.log_indices.clear();
            if self.tab == Tab::Plan && !self.profile_name.is_empty() {
                self.check_plan(id, self.profile_name.clone(), false, cx);
            } else if self.tab == Tab::Logs {
                self.show_logs(cx);
            }
        }
        self.filter(cx);
        cx.notify();
    }
    fn run(&self, p: &Project) -> Option<&Run> {
        self.runs.get(&p.project_id).map(|i| &self.data.runs[*i])
    }
    fn in_page(&self, p: &Project, page: Page) -> bool {
        !p.ignored
            && match page {
                Page::All => !p.archived,
                Page::Running => self
                    .run(p)
                    .is_some_and(|r| r.state.active() || r.state == State::External),
                Page::Starred => p.favorite && !p.archived,
                Page::Archived => p.archived,
                _ => false,
            }
    }
    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.filter(cx);
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        cx.notify();
    }
    fn filter(&mut self, cx: &App) {
        let query = self.search.read(cx).value();
        let mut matches = self
            .data
            .projects
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                self.in_page(p, self.page)
                    && self.filter_state.is_none_or(|state| {
                        self.run(p).map(|r| r.state).unwrap_or_default() == state
                    })
                    && self.stack.as_ref().is_none_or(|s| p.stacks.contains(s))
                    && (query.is_empty() || p.matches(&query))
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        matches.sort_by(|a, b| {
            let (a, b) = (&self.data.projects[*a], &self.data.projects[*b]);
            let time = || {
                b.last_opened
                    .cmp(&a.last_opened)
                    .then_with(|| b.modified_at.cmp(&a.modified_at))
            };
            match self.sort {
                Sort::Recent => time(),
                Sort::Name => a.name.cmp(&b.name),
                Sort::Running => self
                    .in_page(b, Page::Running)
                    .cmp(&self.in_page(a, Page::Running))
                    .then_with(time),
            }
            .then_with(|| a.path.cmp(&b.path))
        });
        self.matches = matches;
    }
    fn favorite(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(p) = self.data.projects.iter_mut().find(|p| p.project_id == id) {
            let favorite = !p.favorite;
            if self.demo {
                p.favorite = favorite;
                self.filter(cx);
                cx.notify();
            } else {
                self.edit(
                    id,
                    Patch {
                        favorite: Some(favorite),
                        ..Default::default()
                    },
                    cx,
                );
            }
        }
    }
    fn find(&mut self, _: &FindProjects, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) || window.has_active_dialog(cx) {
            return;
        }
        if matches!(self.page, Page::Roots | Page::Settings) {
            self.navigate(Page::All, cx)
        }
        self.selection = None;
        self.search.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.search.read(cx).is_composing()
            || self.note.read(cx).is_composing()
            || self.tags.read(cx).is_composing()
            || self.grant_name.read(cx).is_composing()
            || self.log_search.read(cx).is_composing()
            || self.editor.as_ref().is_some_and(|e| e.composing(cx))
    }
    fn prepare_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, name, service)) = self.port_conflict.take()
            && let Some(p) = self.project(&id).cloned()
            && self.selection.as_ref().is_none_or(|active| active == &id)
        {
            self.details(id, window, cx);
            self.editor = Some(PlanEditor::port_issue(&p, &name, &service, window, cx));
            self.profile_name = name;
            self.tab = Tab::Edit;
            self.message.clone_from(&self.last_error);
        }
        if let Some((id, name, review)) = self.pending_review.take()
            && self.project(&id).is_some()
        {
            self.details(id, window, cx);
            self.profile_name = name;
            self.review = Some(review);
            self.tab = Tab::Plan;
        }
        if let Some(id) = self.reveal.clone()
            && self.project(&id).is_some()
        {
            self.reveal = None;
            self.details(id, window, cx);
        }
        if let Some(path) = self.pending_program.take()
            && let Some(editor) = self.editor.as_mut()
        {
            editor.program.update(cx, |state, cx| {
                state.set_value(path.to_string_lossy().into_owned(), window, cx)
            });
        }
    }
}
impl Render for Desk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare_view(window, cx);
        let width = f32::from(window.viewport_size().width) - RAIL - 2. * GUTTER;
        let cols = if self.list {
            1
        } else {
            (((width + GAP) / (272. + GAP)).floor() as usize).clamp(1, 7)
        };
        if cols != self.cols {
            let index = {
                let state = self.scroll.0.borrow();
                let top = -f32::from(state.base_handle.offset().y);
                let count = self.matches.len().div_ceil(self.cols);
                let height = state.last_item_size.map_or(1., |size| {
                    f32::from(size.contents.height) / count.max(1) as f32
                });
                (top / height.max(1.)) as usize * self.cols
            };
            self.scroll
                .scroll_to_item_strict(index / cols, ScrollStrategy::Top);
            self.cols = cols;
        }
        let card_w = ((width + GAP) / cols as f32 - GAP).floor();
        let panel = self
            .selection
            .as_ref()
            .and_then(|id| self.data.projects.iter().find(|p| p.project_id == *id));
        row()
            .size_full()
            .relative()
            .bg(rgb(PAPER))
            .text_color(rgb(INK))
            .text_size(px(14.))
            .image_cache(self.covers.clone())
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::find))
            .on_action(cx.listener(|s, _: &crate::ClosePeek, window, cx| {
                if !s.composing(cx) {
                    window.remove_window();
                }
            }))
            .child(self.rail(cx))
            .child(
                col()
                    .size_full()
                    .min_w_0()
                    .flex_1()
                    .map(|main| match self.page {
                        Page::Roots => main.child(self.roots_page(cx)),
                        Page::Settings => main.child(self.settings_page(cx)),
                        _ => main.child(self.toolbar(cx)).child(self.library(card_w, cx)),
                    })
                    .child(self.footer(cx)),
            )
            .children(panel.map(|p| self.drawer(p, cx)))
    }
}

fn menu<T: Clone + 'static>(
    button: Button,
    items: Vec<(String, T, bool)>,
    cx: &Context<Desk>,
    handler: impl Fn(&mut Desk, T, &mut Window, &mut Context<Desk>) + 'static,
) -> AnyElement {
    let listener = std::rc::Rc::new(
        cx.listener(move |desk, value: &T, window, cx| handler(desk, value.clone(), window, cx)),
    );
    button
        .dropdown_menu(move |mut popup, _, _| {
            for (label, value, selected) in items.iter().cloned() {
                let listener = listener.clone();
                popup = popup.item(
                    PopupMenuItem::new(label)
                        .checked(selected)
                        .on_click(move |_, window, cx| listener(&value, window, cx)),
                );
            }
            popup
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Desk, FindProjects};
    use gpui_kit::{
        AppContext as _, EntityInputHandler as _, TestAppContext, base::Root, px, size,
        test::TestWindowExt as _,
    };

    #[gpui_kit::test]
    fn composed_search_does_not_dismiss_a_panel_or_run_a_project(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut desk = None;
        let handle = cx.open_window(size(px(1210.), px(802.)), |window, cx| {
            let view = cx.new(|cx| Desk::new(true, window, cx));
            desk = Some(view.clone());
            Root::new(view, window, cx)
        });
        let desk = desk.unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let input = desk.read(cx).search.clone();
            let project = desk.read(cx).data.projects[0].project_id.clone();
            input.update(cx, |state, cx| {
                state.focus(window, cx);
                state.replace_and_mark_text_in_range(None, "xiao", Some(4..4), window, cx);
            });
            desk.update(cx, |s, cx| {
                assert!(s.composing(cx));
                s.selection = Some(project.clone());
                s.find(&FindProjects, window, cx);
                assert_eq!(s.selection.as_ref(), Some(&project));
                s.selection = None;
            });
            input.update(cx, |state, cx| {
                state.replace_and_mark_text_in_range(None, "小说", Some(2..2), window, cx);
                state.replace_text_in_range(None, "小说", window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            desk.update(cx, |s, cx| {
                assert!(!s.composing(cx));
                assert!(s.pending_open.is_empty());
                assert!(s.matches.len() < 500 && !s.matches.is_empty());
                assert!(
                    s.matches
                        .iter()
                        .all(|i| s.data.projects[*i].matches("小说"))
                );
                s.details(s.data.projects[s.matches[0]].project_id.clone(), window, cx);
                s.log_search.update(cx, |state, cx| {
                    state.focus(window, cx);
                    state.replace_text_in_range(None, "page=984 ", window, cx);
                });
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("copy-logs", cx);
            let copied = cx.read_from_clipboard().and_then(|v| v.text()).unwrap();
            assert_eq!(copied.lines().count(), 1);
            assert!(copied.contains("page=984 "));
        })
        .unwrap();
    }
}
