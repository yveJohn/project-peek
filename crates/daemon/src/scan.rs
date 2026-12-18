use crate::{App, store::storage};
use notify::{Config, RecommendedWatcher, RecursiveMode, Watcher};
use project_peek_core as core;
use project_peek_protocol::{Fault, Result, Scan};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

fn metadata_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            core::MANIFESTS.contains(&name)
                || matches!(
                    name,
                    "README.md" | "readme.md" | "README.rst" | "README" | ".git"
                )
        })
}

impl App {
    pub fn scan(self: &Arc<Self>, extra: Vec<PathBuf>) -> Result<()> {
        let mut store = self.store();
        let mut roots = store.roots()?;
        let added = !extra.is_empty();
        for input in extra {
            let path = core::real_dir(&input)?;
            if path.starts_with(&self.home) {
                return Err(Fault::invalid("无法索引后台数据目录"));
            }
            if !roots.contains(&path) {
                roots.push(path);
            }
        }
        if added {
            store.set("roots", &roots)?;
            self.watch_roots.notify_one();
        }
        if store.scan.running {
            store.rescan = true;
            return Ok(());
        }
        let standalone = store.standalone_paths()?;
        store.scan = Scan {
            running: true,
            finished_at: store.scan.finished_at,
            ..Default::default()
        };
        self.changed();
        drop(store);
        let app = self.clone();
        tokio::task::spawn_blocking(move || {
            let (mut projects, mut scan) = core::discover(&roots, |progress| {
                if let Ok(mut s) = app.state.try_lock() {
                    s.scan.examined = progress.examined;
                    s.scan.found = progress.found;
                    app.changed();
                }
            });
            // Registration is not a recursive scan grant. Inspect just the
            // selected metadata, including explicitly split workspace members.
            let seen: HashSet<_> = projects.iter().map(|p| p.path.clone()).collect();
            for path in &standalone {
                if seen.contains(path) || path.starts_with(&app.home) {
                    continue;
                }
                scan.examined += 1;
                let refreshed = core::real_dir(path).and_then(|canonical| {
                    if canonical != *path {
                        return Err(Fault::outside());
                    }
                    core::inspect_project(path)
                });
                match refreshed {
                    Ok(project) if project.path == *path => projects.push(project),
                    result if scan.skipped.len() < 500 => {
                        let reason = result.err().unwrap_or_else(Fault::outside).message;
                        scan.skipped.push(format!("{} · {reason}", path.display()));
                    }
                    _ => {}
                }
            }
            scan.found = projects.len();
            scan.finished_at = Some(project_peek_protocol::now());
            let mut store = app.store();
            let mut rerun = std::mem::take(&mut store.rescan);
            if roots != store.roots().unwrap_or_default()
                || standalone != store.standalone_paths().unwrap_or_default()
            {
                // A rename or a removal during discovery must not resurrect
                // an obsolete project by inserting its old path again.
                store.scan.running = false;
                rerun = true;
            } else {
                match store.merge_scan(projects, &scan) {
                    Ok(true) => app.watch_roots.notify_one(),
                    Ok(false) => {}
                    Err(e) => {
                        scan.skipped.push(e.to_string());
                        store.scan = scan;
                    }
                }
            }
            drop(store);
            app.changed();
            if rerun {
                let _ = app.scan(vec![]);
            }
        });
        Ok(())
    }

    pub fn watch(self: &Arc<Self>) {
        let app = self.clone();
        tokio::spawn(async move {
            let (tx, mut rx) = tokio::sync::mpsc::channel::<()>(1);
            loop {
                let home = app.home.clone();
                let (roots, standalone) = {
                    let store = app.store();
                    (
                        store.roots().unwrap_or_default(),
                        store.standalone_paths().unwrap_or_default(),
                    )
                };
                let direct: HashSet<_> = standalone
                    .into_iter()
                    .filter(|p| !roots.iter().any(|root| p.starts_with(root)))
                    .collect();
                let files = direct.clone();
                let watched = roots.clone();
                let sender = tx.clone();
                let watcher = RecommendedWatcher::new(
                    move |res: notify::Result<notify::Event>| {
                        if let Ok(event) = res
                            && !event.kind.is_access()
                            && event.paths.iter().any(|p| {
                                !p.starts_with(&home)
                                    && (files.contains(p)
                                        || p.parent().is_some_and(|dir| {
                                            files.contains(dir) && metadata_file(p)
                                        })
                                        || watched.iter().any(|root| {
                                            p.strip_prefix(root).is_ok_and(|relative| {
                                                !relative.iter().any(|part| {
                                                    core::skipped(&part.to_string_lossy())
                                                })
                                            })
                                        }))
                            })
                        {
                            let _ = sender.try_send(());
                        }
                    },
                    Config::default().with_follow_symlinks(false),
                );
                let mut watcher = match watcher {
                    Ok(w) => w,
                    Err(error) => {
                        eprintln!("watch: {error}");
                        app.watch_roots.notified().await;
                        continue;
                    }
                };
                let paths = roots
                    .into_iter()
                    .map(|p| (p, RecursiveMode::Recursive))
                    .chain(direct.into_iter().map(|p| (p, RecursiveMode::NonRecursive)));
                for (path, mode) in paths {
                    if !core::real_dir(&path).is_ok_and(|current| current == path) {
                        continue;
                    }
                    if let Err(e) = watcher.watch(&path, mode) {
                        app.store()
                            .scan
                            .skipped
                            .push(format!("{} · 监听失败 {e}", path.display()));
                        app.changed();
                    }
                }
                loop {
                    tokio::select! {
                        _=app.watch_roots.notified()=>break,
                        _=app.shutdown.cancelled()=>return,
                        _=rx.recv()=>{
                            tokio::time::sleep(Duration::from_millis(850)).await;
                            while rx.try_recv().is_ok(){}
                            if let Err(e)=app.scan(vec![]){eprintln!("rescan: {e}")}
                        }
                    }
                }
            }
        });
    }

    pub fn remove_root(&self, path: &Path) -> Result<()> {
        let mut store = self.store();
        let mut roots = store.roots()?;
        roots.retain(|p| p != path);
        store.set("roots", &roots)?;
        if store.scan.running {
            store.rescan = true;
        }
        self.watch_roots.notify_one();
        Ok(())
    }

    pub async fn cover(&self, id: &str, file: Option<PathBuf>) -> Result<()> {
        let dir = self.home.join("covers");
        let new = if let Some(file) = file {
            Some(
                tokio::task::spawn_blocking(move || create_cover(&dir, &file))
                    .await
                    .map_err(storage)??,
            )
        } else {
            None
        };
        let store = self.store();
        let mut project = store.project(id)?;
        let old = std::mem::replace(&mut project.cover, new);
        store.save_project(&project)?;
        if let Some(path) = old
            && path.parent() == Some(self.home.join("covers").as_path())
        {
            let _ = std::fs::remove_file(path);
        }
        Ok(())
    }
}

fn create_cover(dir: &Path, file: &Path) -> Result<PathBuf> {
    use image::{ImageReader, Limits};
    let bad = |_| Fault::invalid("封面需要可读取的 PNG、JPEG 或 WebP 图片，最大 32 MB");
    let meta = file.symlink_metadata().map_err(storage)?;
    if meta.len() > 32 * 1024 * 1024 || !meta.is_file() || core::link(&meta) {
        return Err(Fault::invalid("不支持此封面文件或大小"));
    }
    let mut reader = ImageReader::open(file)
        .map_err(storage)?
        .with_guessed_format()
        .map_err(storage)?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)
    ) {
        return Err(Fault::invalid("只支持 PNG、JPEG 或 WebP 图片"));
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(bad)?;
    let thumb = image.resize_to_fill(640, 360, image::imageops::FilterType::Triangle);
    project_peek_protocol::private_dir(dir).map_err(storage)?;
    let dest = dir.join(format!("{}.png", project_peek_protocol::id("cover")));
    thumb.save(&dest).map_err(storage)?;
    Ok(dest)
}
