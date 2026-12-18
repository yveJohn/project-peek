use super::{view::Desk, *};
use std::{path::PathBuf, time::Duration};
use tray_icon::{TrayIcon, TrayIconBuilder, TrayIconEvent, menu};

struct Shell {
    _tray: Option<TrayIcon>,
    view: Option<Entity<Desk>>,
    opening: bool,
    demo: bool,
}
impl Global for Shell {}

pub fn diagnostic(message: &str) {
    eprintln!("{message}");
    if let Ok(dir) = peek::data_dir()
        && let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("desktop.log"))
    {
        let _ = writeln!(f, "{} {message}", peek::now());
    }
    rfd::MessageDialog::new()
        .set_title(peek::DISPLAY_NAME)
        .set_level(rfd::MessageLevel::Error)
        .set_description(message)
        .show();
}

fn tray() -> anyhow::Result<TrayIcon> {
    let mut data = vec![0; 36 * 36 * 4];
    for y in 0..36usize {
        for x in 0..36usize {
            let inside = |l, r, t, b| x >= l && x <= r && y >= t && y <= b;
            if inside(3, 13, 4, 15)
                || inside(19, 31, 4, 15)
                || inside(3, 13, 21, 31)
                || inside(19, 24, 21, 31)
                || inside(25, 31, 21, 26)
            {
                let c = if cfg!(windows) {
                    [79, 212, 165, 255]
                } else {
                    [0, 0, 0, 255]
                };
                data[(y * 36 + x) * 4..][..4].copy_from_slice(&c);
            }
        }
    }
    let open = menu::MenuItem::with_id("show", format!("打开 {}", peek::DISPLAY_NAME), true, None);
    let quit = menu::MenuItem::with_id("quit", "退出…", true, None);
    let menu = menu::Menu::with_items(&[&open, &menu::PredefinedMenuItem::separator(), &quit])?;
    let builder = TrayIconBuilder::new()
        .with_tooltip(peek::DISPLAY_NAME)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_menu_on_right_click(true);
    let icon = tray_icon::Icon::from_rgba(data, 36, 36)?;
    #[cfg(target_os = "macos")]
    let builder = builder.with_icon_templated(icon);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.with_icon(icon);
    Ok(builder.build()?)
}

pub fn launch(cx: &mut App, home: PathBuf, demo: bool) {
    cx.set_quit_mode(QuitMode::Explicit);
    let tray = match tray() {
        Ok(icon) => Some(icon),
        Err(e) => {
            diagnostic(&format!(
                "无法创建系统托盘。关闭窗口将退出桌面进程，后台服务不受影响。\n{e}"
            ));
            cx.set_quit_mode(QuitMode::LastWindowClosed);
            None
        }
    };
    cx.set_global(Shell {
        _tray: tray,
        view: None,
        opening: false,
        demo,
    });
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k"
            } else {
                "ctrl-k"
            },
            FindProjects,
            None,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-w"
            } else {
                "ctrl-w"
            },
            ClosePeek,
            None,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-q"
            } else {
                "ctrl-q"
            },
            QuitPeek,
            None,
        ),
    ]);
    cx.on_action(|_: &ShowPeek, cx| show(cx));
    cx.on_action(|_: &QuitPeek, cx| {
        if !composing(cx) {
            quit(cx)
        }
    });
    cx.on_action(|_: &ClosePeek, cx| {
        if composing(cx) {
            return;
        }
        if let Some(w) = cx.windows().first().copied() {
            cx.defer(move |cx| {
                let _ = w.update(cx, |_, window, _| window.remove_window());
            });
        }
    });
    use gpui_kit::component::input;
    cx.set_menus(vec![
        Menu::new(peek::DISPLAY_NAME).items([
            MenuItem::action(format!("打开 {}", peek::DISPLAY_NAME), ShowPeek),
            MenuItem::action("搜索项目", FindProjects),
            MenuItem::separator(),
            MenuItem::action("关闭窗口", ClosePeek),
            MenuItem::action(format!("退出 {}", peek::DISPLAY_NAME), QuitPeek),
        ]),
        Menu::new("编辑").items([
            MenuItem::action("撤销", input::Undo),
            MenuItem::action("重做", input::Redo),
            MenuItem::separator(),
            MenuItem::action("剪切", input::Cut),
            MenuItem::action("复制", input::Copy),
            MenuItem::action("粘贴", input::Paste),
            MenuItem::action("全选", input::SelectAll),
        ]),
    ]);
    show(cx);
    let activation = home.join("activate");
    #[cfg(all(target_os = "macos", feature = "ui-driver"))]
    let test_click = std::env::var_os("GPUI_KIT_DRIVER").map(|_| home.join("test-tray-click"));
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let mut open = activation.exists() && fs::remove_file(&activation).is_ok();
            #[cfg(all(target_os = "macos", feature = "ui-driver"))]
            if let Some(file) = &test_click
                && file.exists()
                && fs::remove_file(file).is_ok()
            {
                let tray = cx.update(|cx| cx.global::<Shell>()._tray.clone());
                if let Some(item) = tray.and_then(|tray| tray.ns_status_item()) {
                    let window_number = driver_click_status_item(&item);
                    let _ = fs::write(file.with_extension("result"), window_number.to_string());
                }
            }
            let mut exit = false;
            while let Ok(event) = menu::MenuEvent::receiver().try_recv() {
                match event.id.as_ref() {
                    "show" => open = true,
                    "quit" => exit = true,
                    _ => {}
                }
            }
            while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                if matches!(
                    event,
                    TrayIconEvent::Click {
                        button: tray_icon::MouseButton::Left,
                        button_state: tray_icon::MouseButtonState::Up,
                        ..
                    }
                ) {
                    open = true
                }
            }
            if open {
                cx.update(show);
            }
            if exit {
                cx.update(quit);
            }
        }
    })
    .detach();
}

// The UI test sends events only to our own native NSStatusItem. This goes
// through AppKit hit testing, tray-icon and the production event receiver.
#[cfg(all(target_os = "macos", feature = "ui-driver"))]
fn driver_click_status_item(item: &objc2_app_kit::NSStatusItem) -> isize {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
    let mtm = MainThreadMarker::new().expect("AppKit thread");
    let button = item.button(mtm).expect("status button");
    let window = button.window().expect("status window");
    let frame = button.frame();
    let mut point = frame.origin;
    point.x += frame.size.width / 2.0;
    point.y += frame.size.height / 2.0;
    let target = button.hitTest(point).expect("status button hit target");
    let number = window.windowNumber();
    for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, point, NSEventModifierFlags::empty(), 0., number, None, 1, 1, 1.,
        ).expect("status event");
        assert_eq!(event.window(mtm).unwrap().windowNumber(), number);
        if kind == NSEventType::LeftMouseDown {
            target.mouseDown(&event);
        } else {
            target.mouseUp(&event);
        }
    }
    number
}

fn composing(cx: &App) -> bool {
    cx.global::<Shell>()
        .view
        .as_ref()
        .is_some_and(|v| v.read(cx).composing(cx))
}

fn quit(cx: &mut App) {
    if let Some(view) = cx.global::<Shell>().view.clone() {
        view.update(cx, |view, cx| view.quit(cx));
    } else {
        cx.quit()
    }
}

pub fn show(cx: &mut App) {
    let Some(shell) = cx.try_global::<Shell>() else {
        return;
    };
    if shell.opening {
        return;
    }
    let demo = shell.demo;
    if let Some(window) = cx.windows().first().copied() {
        let _ = window.update(cx, |_, window, cx| {
            cx.activate(true);
            window.activate_window()
        });
        return;
    }
    cx.global_mut::<Shell>().opening = true;
    let bounds = Bounds::centered(None, size(px(1210.), px(802.)), cx);
    let task = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(840.), px(560.))),
            titlebar: Some(TitlebarOptions {
                title: Some(peek::DISPLAY_NAME.into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        cx,
        move |window, cx| {
            let old = cx.global::<Shell>().view.clone();
            let desk = old.unwrap_or_else(|| cx.new(|cx| Desk::new(demo, window, cx)));
            let focus = desk.read(cx).focus.clone();
            window.focus(&focus, cx);
            desk
        },
    );
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let shell = cx.global_mut::<Shell>();
            shell.opening = false;
            match result {
                Ok((_, view)) => {
                    shell.view = Some(view);
                    if std::env::var_os("GPUI_KIT_DRIVER").is_none() {
                        cx.activate(true);
                    }
                }
                Err(e) => {
                    diagnostic(&format!(
                        "无法创建图形窗口，请检查显卡和系统版本。后台不受影响。\n{e}"
                    ));
                    cx.quit();
                }
            }
        });
    })
    .detach();
}
