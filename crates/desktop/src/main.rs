#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod demo;
mod shell;
mod view;

use gpui_kit::{
    component::{self, Theme, ThemeMode},
    *,
};
use project_peek_protocol as peek;
use std::{fs, io::Write};

actions!(peek, [FindProjects, QuitPeek, ClosePeek, ShowPeek]);

fn main() {
    match std::panic::catch_unwind(start) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => shell::diagnostic(&e.to_string()),
        Err(_) => shell::diagnostic(
            "图形界面意外退出，请检查系统版本、图形驱动及数据目录内的 desktop.log。后台和 MCP 不受影响。",
        ),
    }
}

fn start() -> anyhow::Result<()> {
    let demo = std::env::args().any(|a| a == "--demo");
    let home = peek::data_dir()?;
    peek::private_dir(&home)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(home.join("desktop.lock"))?;
    if let Err(e) = lock.try_lock() {
        match e {
            fs::TryLockError::WouldBlock => {
                fs::write(home.join("activate"), b"show")?;
                return Ok(());
            }
            fs::TryLockError::Error(e) => return Err(e.into()),
        }
    }
    let diagnostics = home.join("desktop.log");
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&diagnostics)
        {
            let _ = writeln!(f, "{} {info}", peek::now());
        }
        hook(info);
    }));
    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);
    app.on_reopen(shell::show);
    app.run(move |cx| {
        gpui_kit::init(cx);
        component::set_locale("zh-CN");
        Theme::change(ThemeMode::Light, None, cx);
        Theme::update(cx, |theme| {
            theme.primary = rgb(0x176e55).into();
            theme.primary_foreground = rgb(0xffffff).into();
            theme.primary_hover = rgb(0x125d48).into();
            theme.ring = rgb(0x68c6a3).into();
            theme.button_primary = rgb(0x146c54).into();
            theme.button_primary_hover = rgb(0x11563f).into();
            theme.button_primary_active = rgb(0x0e4835).into();
            theme.button_primary_foreground = rgb(0xffffff).into();
        });
        shell::launch(cx, home, demo);
    });
    drop(lock);
    Ok(())
}
