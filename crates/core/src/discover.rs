use crate::{identity, link, real_dir, skipped};
use globset::{GlobBuilder, GlobMatcher};
use project_peek_protocol::{
    self as peek, Fault, Profile, Project, Readiness, Result, Scan, Service,
};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const MANIFESTS: &[&str] = &[
    "package.json",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    ".npmrc",
    ".yarnrc.yml",
    ".pnp.cjs",
    "go.mod",
    "go.sum",
    "go.work",
    "go.work.sum",
    "Cargo.toml",
    "Cargo.lock",
    "pyproject.toml",
    "poetry.lock",
    "uv.lock",
    "composer.json",
    "composer.lock",
    "compose.yml",
    "compose.yaml",
    "docker-compose.yml",
    "docker-compose.yaml",
    "compose.override.yaml",
    "compose.override.yml",
    "docker-compose.override.yml",
    "docker-compose.override.yaml",
];
const COMPOSE: &[&str] = &[
    "compose.yml",
    "compose.yaml",
    "docker-compose.yml",
    "docker-compose.yaml",
];
const MARKERS: &[&str] = &[
    "package.json",
    "Cargo.toml",
    "go.mod",
    "go.work",
    "pyproject.toml",
    "composer.json",
    "pnpm-workspace.yaml",
    ".git",
];

fn regular(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && !link(&m))
}
fn modified(m: &fs::Metadata) -> u64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn read_text(path: &Path, limit: u64) -> Option<String> {
    if !regular(path) {
        return None;
    }
    let mut out = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(limit)
        .read_to_end(&mut out)
        .ok()?;
    Some(String::from_utf8_lossy(&out).into_owned())
}

fn package(dir: &Path, name: &str) -> Option<Value> {
    let text = read_text(&dir.join(name), 2 * 1024 * 1024)?;
    if name.ends_with(".toml") {
        toml::from_str::<toml::Value>(&text)
            .ok()
            .and_then(|x| serde_json::to_value(x).ok())
    } else {
        serde_json::from_str(&text).ok()
    }
}

fn readme(dir: &Path) -> String {
    let Some(text) = ["README.md", "readme.md", "README", "README.rst"]
        .into_iter()
        .find_map(|n| read_text(&dir.join(n), 32768))
    else {
        return String::new();
    };
    let mut para = vec![];
    let mut code = false;
    let mut frontmatter = text.starts_with("---\n");
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if frontmatter {
            if i > 0 && line == "---" {
                frontmatter = false
            }
            continue;
        }
        if line.starts_with("```") {
            code = !code;
            continue;
        }
        if code
            || line.starts_with(['#', '!', '<', '[', '|'])
            || line.is_empty()
            || line.chars().all(|c| c == '-' || c == '=')
        {
            if !para.is_empty() {
                break;
            }
            continue;
        }
        para.push(line);
    }
    para.join(" ").chars().take(280).collect()
}

fn http() -> Readiness {
    Readiness::Http {
        port: None,
        path: "/".into(),
        status: None,
        https: false,
    }
}
fn candidate(profile: &str, program: &str, args: &[&str], ready: Readiness) -> Profile {
    let name = if matches!(ready, Readiness::Alive) {
        "app"
    } else {
        "web"
    };
    let service = Service {
        name: name.into(),
        program: program.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        cwd: ".".into(),
        env: Default::default(),
        depends_on: vec![],
        ready,
        timeout_secs: 60,
        stop: None,
        macos: None,
        windows: None,
    };
    Profile {
        name: profile.into(),
        services: vec![service],
        entry: (name == "web").then(|| name.into()),
    }
}

fn node(p: &mut Project, package: &Value) {
    let declared = package["packageManager"]
        .as_str()
        .and_then(|s| s.split('@').next());
    let mut choices = BTreeSet::new();
    if let Some(tool) = declared.filter(|tool| matches!(*tool, "npm" | "pnpm" | "yarn" | "bun")) {
        choices.insert(tool);
    }
    for (lock, tool) in [
        ("pnpm-lock.yaml", "pnpm"),
        ("package-lock.json", "npm"),
        ("npm-shrinkwrap.json", "npm"),
        ("yarn.lock", "yarn"),
        ("bun.lockb", "bun"),
        ("bun.lock", "bun"),
    ] {
        if regular(&p.path.join(lock)) {
            choices.insert(tool);
        }
    }
    if choices.is_empty() {
        choices.insert("npm");
    }
    let conflict = choices.len() > 1;
    if conflict {
        p.hints
            .push("包管理器声明与锁文件冲突，请手动选择方案。".into())
    }
    p.stacks.push("Node.js".into());
    for (lib, label) in [
        ("typescript", "TypeScript"),
        ("react", "React"),
        ("vue", "Vue"),
        ("nuxt", "Nuxt"),
        ("next", "Next.js"),
        ("vite", "Vite"),
        ("svelte", "Svelte"),
        ("electron", "Electron"),
    ] {
        if !package["dependencies"][lib].is_null() || !package["devDependencies"][lib].is_null() {
            p.stacks.push(label.into())
        }
    }
    for tool in choices {
        p.stacks.push(tool.into());
        for script in ["dev", "start"] {
            if let Some(cmd) = package["scripts"][script]
                .as_str()
                .filter(|s| !s.trim().is_empty())
            {
                let mode = if cmd.contains("electron")
                    || cmd.contains("tauri dev")
                    || cmd.contains(" --watch") && cmd.starts_with("tsc")
                {
                    Readiness::Alive
                } else {
                    http()
                };
                let name = if conflict {
                    format!("{tool}-{script}")
                } else {
                    script.into()
                };
                p.profiles
                    .push(candidate(&name, tool, &["run", script], mode));
            }
        }
    }
}

fn append(p: &mut Project, mut profile: Profile, slug: &str) {
    if p.profiles.iter().any(|other| other.name == profile.name) {
        profile.name = format!("{}-{slug}", profile.name);
    }
    p.profiles.push(profile)
}

fn inspect(path: PathBuf) -> Project {
    let mut p = Project {
        project_id: peek::id("p"),
        identity: identity(&path),
        name: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned(),
        modified_at: fs::metadata(&path)
            .map(|m| modified(&m))
            .unwrap_or_default(),
        path: path.clone(),
        ..Project::default()
    };
    let has = |s: &str| regular(&path.join(s));
    let mut descriptors = vec![];
    if has("package.json") {
        if let Some(meta) = package(&path, "package.json") {
            node(&mut p, &meta);
            descriptors.push(meta["description"].clone())
        } else {
            p.stacks.push("Node.js".into());
            p.hints
                .push("package.json 格式错误或过大，请检查清单。".into())
        }
    }
    if has("go.mod") || has("go.work") {
        p.stacks.push("Go".into());
        if has("main.go") && !path.join("cmd").is_dir() {
            append(
                &mut p,
                candidate("dev", "go", &["run", "."], Readiness::Alive),
                "go",
            )
        } else {
            p.hints
                .push("请指定 Go 入口，例如 go run ./cmd/api。".into())
        }
    }
    if has("Cargo.toml") {
        p.stacks.push("Rust".into());
        let cargo = package(&path, "Cargo.toml").unwrap_or_default();
        descriptors.push(cargo["package"]["description"].clone());
        if has("src/main.rs") && !path.join("src/bin").is_dir() && cargo["bin"].is_null() {
            append(
                &mut p,
                candidate("dev", "cargo", &["run"], Readiness::Alive),
                "rust",
            )
        } else {
            p.hints
                .push("请指定 Rust 二进制入口，例如 cargo run --bin app。".into())
        }
    }
    if has("pyproject.toml") {
        p.stacks.push("Python".into());
        let meta = package(&path, "pyproject.toml").unwrap_or_default();
        descriptors.extend([
            meta["project"]["description"].clone(),
            meta["tool"]["poetry"]["description"].clone(),
        ]);
        if has("main.py") && !has("app.py") {
            append(
                &mut p,
                candidate(
                    "dev",
                    if cfg!(windows) { "python" } else { "python3" },
                    &["main.py"],
                    Readiness::Alive,
                ),
                "python",
            )
        } else {
            p.hints.push("请指定 Python 文件或模块入口。".into())
        }
    }
    if has("composer.json") {
        p.stacks.push("PHP".into());
        descriptors
            .push(package(&path, "composer.json").unwrap_or_default()["description"].clone());
        if has("artisan") {
            append(
                &mut p,
                candidate("dev", "php", &["artisan", "serve"], http()),
                "php",
            )
        } else {
            p.hints.push("请指定 PHP 入口及监听地址。".into())
        }
    }
    if COMPOSE.iter().any(|n| has(n)) {
        p.stacks.push("Compose".into());
        p.hints.push("可配置 docker compose up 前台运行，按需设置 docker compose stop，工具不会清理卷或镜像。".into());
    }
    if path.join(".git").symlink_metadata().is_ok() {
        p.stacks.push("Git".into());
    }
    p.description = descriptors
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(|s| s.chars().take(500).collect())
        .unwrap_or_else(|| readme(&path));
    p
}

pub fn inspect_project(input: &Path) -> Result<Project> {
    let path = real_dir(input)?;
    fs::read_dir(&path)
        .map_err(|_| Fault::new("PERMISSION_DENIED", "无法读取项目目录", "请检查文件权限"))?;
    Ok(inspect(path))
}

struct Workspace {
    path: PathBuf,
    globs: Vec<(bool, GlobMatcher)>,
}
impl Workspace {
    fn read(dir: &Path) -> Option<Self> {
        let node_manifest = package(dir, "package.json").unwrap_or_default();
        let mut patterns = vec![];
        let ws = &node_manifest["workspaces"];
        let cargo = package(dir, "Cargo.toml").unwrap_or_default();
        for group in [ws, &ws["packages"], &cargo["workspace"]["members"]] {
            if let Some(array) = group.as_array() {
                patterns.extend(array.iter().filter_map(Value::as_str).map(String::from));
            }
        }
        if let Some(exclude) = cargo["workspace"]["exclude"].as_array() {
            patterns.extend(
                exclude
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|p| format!("!{p}")),
            );
        }
        if let Some(data) = read_text(&dir.join("pnpm-workspace.yaml"), 128 * 1024) {
            let mut packages = false;
            for line in data.lines() {
                let line = line.split('#').next().unwrap_or("").trim_end();
                if line.is_empty() {
                    continue;
                }
                if !line.starts_with(char::is_whitespace) && !line.starts_with('-') {
                    let key = line.strip_prefix("packages:").map(str::trim);
                    packages = key == Some("");
                    // pnpm also accepts a flow sequence on the same line.
                    if let Some(list) = key
                        .and_then(|v| v.strip_prefix('['))
                        .and_then(|v| v.strip_suffix(']'))
                    {
                        let mut item = String::new();
                        let mut quote = None;
                        let mut braces = 0u32;
                        for c in list.chars().chain([',']) {
                            match c {
                                '"' | '\'' if quote.is_none() => quote = Some(c),
                                c if quote == Some(c) => quote = None,
                                ',' if quote.is_none() && braces == 0 => {
                                    if !item.trim().is_empty() {
                                        patterns.push(item.trim().to_owned());
                                    }
                                    item.clear();
                                }
                                c => {
                                    if c == '{' {
                                        braces += 1;
                                    }
                                    if c == '}' {
                                        braces = braces.saturating_sub(1);
                                    }
                                    item.push(c)
                                }
                            }
                        }
                    }
                }
                if packages && let Some(line) = line.trim().strip_prefix('-') {
                    patterns.push(line.trim().trim_matches(['\'', '"']).to_string());
                }
            }
        }
        if let Some(data) = read_text(&dir.join("go.work"), 128 * 1024) {
            let mut group = false;
            for line in data.lines() {
                let line = line.split("//").next().unwrap_or("").trim();
                if line == ")" {
                    group = false;
                    continue;
                }
                if line == "use (" {
                    group = true;
                    continue;
                }
                if group || line.starts_with("use ") {
                    patterns.push(
                        line.trim_start_matches("use ")
                            .trim()
                            .trim_matches('"')
                            .to_owned(),
                    );
                }
            }
        }
        let globs = patterns
            .into_iter()
            .filter_map(|p| {
                let value = p
                    .trim_start_matches('!')
                    .trim_start_matches("./")
                    .trim_end_matches('/');
                GlobBuilder::new(value)
                    .literal_separator(true)
                    .build()
                    .ok()
                    .map(|g| (p.starts_with('!'), g.compile_matcher()))
            })
            .collect::<Vec<_>>();
        (!globs.is_empty()).then(|| Self {
            path: dir.into(),
            globs,
        })
    }
    fn member(&self, path: &Path) -> bool {
        let Ok(relative) = path.strip_prefix(&self.path) else {
            return false;
        };
        self.globs
            .iter()
            .rfind(|(_, g)| g.is_match(relative))
            .is_some_and(|(exclude, _)| !*exclude)
    }
}

struct Walker<'a, F> {
    seen: HashSet<String>,
    projects: Vec<Project>,
    status: Scan,
    report: &'a mut F,
}

impl<F: FnMut(&Scan)> Walker<'_, F> {
    fn skip(&mut self, path: &Path, reason: &str) {
        if self.status.skipped.len() < 500 {
            self.status
                .skipped
                .push(format!("{} · {reason}", path.display()));
        }
    }
    fn visit(&mut self, path: &Path, workspace: Option<&Workspace>, depth: usize) -> u64 {
        if depth > 128 {
            self.skip(path, "层级过深");
            return 0;
        }
        if !self.seen.insert(identity(path)) {
            return 0;
        }
        let items = match fs::read_dir(path) {
            Ok(items) => items,
            Err(e) => {
                self.skip(path, &e.to_string());
                return 0;
            }
        };
        self.status.examined += 1;
        let mut children = vec![];
        let mut marker = false;
        let mut latest = 0;
        for item in items {
            let entry = match item {
                Ok(e) => e,
                Err(e) => {
                    self.skip(path, &e.to_string());
                    continue;
                }
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == ".git" {
                marker = true
            }
            if skipped(&name) {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(e) => {
                    self.skip(&entry.path(), &e.to_string());
                    continue;
                }
            };
            if link(&meta) {
                self.skip(&entry.path(), "链接或目录联接");
                continue;
            }
            if meta.is_dir() {
                children.push(entry.path());
                continue;
            }
            if meta.is_file() {
                marker |= MARKERS.contains(&name.as_ref()) || COMPOSE.contains(&name.as_ref());
                latest = latest.max(modified(&meta))
            }
        }
        if marker && path.to_str().is_none() {
            self.skip(path, "路径编码无效");
            return latest;
        }
        let local_ws = if marker { Workspace::read(path) } else { None };
        let grouped = workspace.is_some_and(|w| w.member(path));
        let mut project = (marker && !grouped).then(|| inspect(path.to_owned()));
        if project.is_some() {
            self.status.found += 1;
        }
        if self.status.examined % 32 == 1 {
            (self.report)(&self.status)
        }
        children.sort();
        for child in children {
            latest = latest.max(self.visit(&child, local_ws.as_ref().or(workspace), depth + 1));
        }
        if let Some(mut project) = project.take() {
            if latest > 0 {
                project.modified_at = latest;
            }
            if local_ws.is_some() {
                project.stacks.push("Workspace".into());
                project
                    .hints
                    .push("工作区已合并，可在启动方案中指定子目录，也可单独添加子项目。".into())
            }
            self.projects.push(project)
        }
        latest
    }
}

/// An explicit scan only reads metadata, recognized manifests and the README prefix.
pub fn discover(roots: &[PathBuf], mut progress: impl FnMut(&Scan)) -> (Vec<Project>, Scan) {
    let mut walker = Walker {
        seen: HashSet::new(),
        projects: vec![],
        status: Scan {
            running: true,
            ..Scan::default()
        },
        report: &mut progress,
    };
    let mut paths = roots.to_vec();
    paths.sort_by_key(|p| p.components().count());
    for root in paths {
        match real_dir(&root) {
            Ok(dir) if dir == root => {
                walker.visit(&dir, None, 0);
            }
            Ok(_) => walker.skip(&root, "目录指向已改变，请重新选择"),
            Err(e) => walker.skip(&root, &e.message),
        }
    }
    walker.status.running = false;
    walker.status.finished_at = Some(peek::now());
    (walker.projects, walker.status)
}
