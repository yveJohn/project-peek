use crate::{MANIFESTS, identity, link, read_text, real_dir, work_dir};
use project_peek_protocol::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashSet},
    env,
    ffi::OsString,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && name != "."
        && name != ".."
}
fn env_name(name: &str) -> bool {
    name.len() <= 128
        && name.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn validate_profiles(root: &Path, profiles: &[Profile]) -> Result<()> {
    if profiles.len() > 32 {
        return Err(Fault::invalid("最多保存 32 个启动方案"));
    }
    let mut names = HashSet::new();
    for p in profiles {
        if !valid_name(&p.name) || !names.insert(&p.name) {
            return Err(Fault::invalid("启动方案名称无效或重复"));
        }
        validate(root, p)?;
    }
    Ok(())
}

fn valid_command(spec: &CommandSpec) -> bool {
    !spec.program.trim().is_empty()
        && !spec.program.contains(['\0', '\n', '\r'])
        && spec.args.len() <= 256
        && spec
            .args
            .iter()
            .all(|s| s.len() <= 32768 && !s.contains('\0'))
}

pub fn validate(root: &Path, p: &Profile) -> Result<()> {
    if p.services.is_empty() || p.services.len() > 32 {
        return Err(Fault::invalid("每个方案需要 1 至 32 项服务"));
    }
    let mut names = HashSet::new();
    for s in &p.services {
        if !valid_name(&s.name) || !names.insert(&s.name) {
            return Err(Fault::invalid("服务名称无效或重复"));
        }
        if !valid_command(&s.command())
            || [&s.windows, &s.macos, &s.stop]
                .into_iter()
                .flatten()
                .any(|c| !valid_command(c))
        {
            return Err(Fault::invalid("请检查程序与参数数组"));
        }
        work_dir(root, &s.cwd)?;
        if !(1..=3600).contains(&s.timeout_secs) {
            return Err(Fault::invalid("超时应为 1 至 3600 秒"));
        }
        for (key, value) in &s.env {
            if !env_name(key)
                || !(value.strip_prefix("env:").is_some_and(env_name)
                    || value.strip_prefix("keychain:").is_some_and(valid_name))
            {
                return Err(Fault::invalid(
                    "环境变量只能使用 env:名称 或 keychain:名称 引用",
                ));
            }
        }
        if let Readiness::Http {
            port, path, status, ..
        } = &s.ready
            && (*port == Some(0)
                || status.is_some_and(|s| !(200..400).contains(&s))
                || !valid_http_path(path))
        {
            return Err(Fault::invalid(
                "请使用有效端口、本机相对 HTTP 路径和 2xx 或 3xx 状态码",
            ));
        }
    }
    if p.entry.as_ref().is_some_and(|name| {
        !p.services
            .iter()
            .any(|s| &s.name == name && matches!(s.ready, Readiness::Http { .. }))
    }) {
        return Err(Fault::invalid("默认访问入口必须指向使用 HTTP 探测的服务"));
    }
    layers(p)?;
    Ok(())
}

pub fn valid_http_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(['\\', '#', '?'])
        && !path.chars().any(|c| c.is_control() || c.is_whitespace())
        && path.len() <= 2048
}

pub fn local_url(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
        && url.port_or_known_default().is_some()
        && url.query().is_none()
        && url.fragment().is_none()
        && !value.contains('\\')
}

/// Stable topological order. Each vector contains services with no dependency on one another.
pub fn layers(profile: &Profile) -> Result<Vec<Vec<usize>>> {
    let mut done = HashSet::new();
    let mut levels = vec![];
    while done.len() < profile.services.len() {
        let next = profile
            .services
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                !done.contains(&s.name) && s.depends_on.iter().all(|d| done.contains(d))
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if next.is_empty() {
            return Err(Fault::invalid("服务依赖存在循环、重复或引用了不存在的服务"));
        }
        for i in &next {
            done.insert(&profile.services[*i].name);
        }
        levels.push(next);
    }
    Ok(levels)
}

pub fn runtime_dirs() -> Vec<PathBuf> {
    let mut paths: Vec<_> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).filter(|p| p.is_absolute()).collect())
        .unwrap_or_default();
    #[cfg(unix)]
    {
        paths.extend(
            [
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/usr/bin",
                "/bin",
                "/usr/sbin",
                "/sbin",
                "/usr/local/go/bin",
            ]
            .map(PathBuf::from),
        );
    }
    if let Some(home) = env::home_dir() {
        for part in [
            ".local/bin",
            ".cargo/bin",
            ".bun/bin",
            ".volta/bin",
            "Library/pnpm",
            ".nvm/current/bin",
            ".asdf/shims",
            ".local/share/mise/shims",
            ".pyenv/shims",
        ] {
            paths.push(home.join(part));
        }
        for part in ["nodejs", "golang", "go", "python", "php", "java", "rust"] {
            paths.push(home.join(".vfox/sdks").join(part).join("bin"));
        }
    }
    let mut seen = HashSet::new();
    paths.retain(|p| seen.insert(p.clone()) && p.is_dir());
    paths
}
pub fn runtime_path() -> OsString {
    env::join_paths(runtime_dirs()).unwrap_or_default()
}

pub fn resolve(program: &str, root: &Path, cwd: &Path) -> Option<PathBuf> {
    let path = Path::new(program);
    let mut options = if path.is_absolute() {
        vec![path.to_owned()]
    } else if path.components().count() > 1 {
        let resolved = dunce::canonicalize(cwd.join(path)).ok()?;
        if !resolved.starts_with(root) {
            return None;
        }
        vec![resolved]
    } else {
        runtime_dirs()
            .into_iter()
            .map(|dir| dir.join(path))
            .collect()
    };
    #[cfg(windows)]
    {
        options = options
            .into_iter()
            .flat_map(|p| {
                if p.extension().is_none() {
                    ["exe", "cmd", "bat", "com"]
                        .map(|ext| p.with_extension(ext))
                        .to_vec()
                } else {
                    vec![p]
                }
            })
            .collect();
    }
    options.drain(..).find(|p| {
        let Ok(meta) = fs::metadata(p) else {
            return false;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                return false;
            }
        }
        meta.is_file()
    })
}

fn hash_file(path: &Path, root: &Path, hash: &mut Sha256) -> Result<()> {
    let err = |_: io::Error| Fault::invalid(format!("无法读取审批文件 {}", path.display()));
    let metadata = path.symlink_metadata().map_err(err)?;
    if link(&metadata)
        || !metadata.is_file()
        || !dunce::canonicalize(path).is_ok_and(|p| p.starts_with(root))
    {
        return Err(Fault::outside());
    }
    if metadata.len() > 64 * 1024 * 1024 {
        return Err(Fault::invalid("审批文件超过 64 MB，请检查清单和脚本"));
    }
    hash.update(path.to_string_lossy().as_bytes());
    hash.update(metadata.len().to_le_bytes());
    let mut file = fs::File::open(path).map_err(err)?;
    let mut buf = [0; 32768];
    loop {
        let n = file.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(())
}

fn collect_script_file(dir: &Path, token: &str, files: &mut BTreeSet<PathBuf>) {
    let token = token.trim_matches(['\'', '"', ';', '|', '&']);
    let token = token
        .strip_prefix("--")
        .and_then(|v| v.split_once('='))
        .map_or(token, |(_, value)| value);
    if token.starts_with('-') || token.contains("://") || token.is_empty() {
        return;
    }
    let path = dir.join(token);
    if (token.starts_with("./")
        || path.extension().and_then(|p| p.to_str()).is_some_and(|ex| {
            matches!(
                ex,
                "js" | "ts"
                    | "mjs"
                    | "cjs"
                    | "cts"
                    | "mts"
                    | "jsx"
                    | "tsx"
                    | "py"
                    | "rb"
                    | "sh"
                    | "bash"
                    | "zsh"
                    | "cmd"
                    | "bat"
                    | "ps1"
                    | "go"
                    | "php"
                    | "rs"
                    | "json"
                    | "toml"
                    | "yaml"
                    | "yml"
            )
        }))
        && path
            .symlink_metadata()
            .is_ok_and(|m| !m.is_dir() || link(&m))
    {
        files.insert(path);
    }
}

fn review_command(
    command: &CommandSpec,
    root: &Path,
    cwd: &Path,
    files: &mut BTreeSet<PathBuf>,
    missing: &mut Vec<String>,
    hash: &mut Sha256,
) -> Result<(CommandSpec, Vec<String>)> {
    let mut cmd = command.clone();
    let mut scripts = vec![];
    if let Some(exe) = resolve(&cmd.program, root, cwd) {
        let actual = dunce::canonicalize(&exe).map_err(|_| Fault::invalid("程序路径已变化"))?;
        hash.update(actual.as_os_str().as_encoded_bytes());
        hash.update(identity(&actual));
        if actual.starts_with(root) {
            files.insert(actual);
        }
        cmd.program = exe.to_string_lossy().into_owned();
    } else {
        missing.push(cmd.program.clone())
    }
    let manager = Path::new(&cmd.program)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if matches!(manager.as_str(), "npm" | "pnpm" | "yarn" | "bun") {
        let script = match cmd.args.first().map(String::as_str) {
            Some("run" | "run-script") => cmd.args.get(1).map(String::as_str),
            Some(name @ ("dev" | "start" | "preview")) => Some(name),
            _ => None,
        };
        if let Some(name) = script {
            let text = read_text(&cwd.join("package.json"), 2 * 1024 * 1024)
                .ok_or_else(|| Fault::invalid("无法读取 package.json"))?;
            let pkg: serde_json::Value =
                serde_json::from_str(&text).map_err(|_| Fault::invalid("package.json 解析失败"))?;
            if pkg["scripts"][name].as_str().is_none() {
                missing.push(format!("package.json 中的 {name} 脚本"))
            }
            for key in [format!("pre{name}"), name.to_owned(), format!("post{name}")] {
                if let Some(script) = pkg["scripts"][&key].as_str() {
                    scripts.push(format!("{key} → {script}"));
                    // Only tokenize the script. Do not evaluate shell expansions
                    // or invoke a shell when resolving quoted relative file names.
                    for token in shlex::Shlex::new(script) {
                        collect_script_file(cwd, &token, files)
                    }
                    // Also recognize literal backslashes in Windows npm scripts.
                    if cfg!(windows) || script.contains(['&', '|', ';']) {
                        for token in script
                            .split(|c: char| c.is_whitespace() || matches!(c, '&' | '|' | ';'))
                        {
                            collect_script_file(cwd, token, files)
                        }
                    }
                }
            }
            if ["dependencies", "devDependencies"]
                .iter()
                .any(|key| pkg[*key].as_object().is_some_and(|m| !m.is_empty()))
                && !cwd.join("node_modules").is_dir()
                && !root.join("node_modules").is_dir()
                && !cwd.join(".pnp.cjs").is_file()
            {
                missing.push("项目依赖 node_modules（请自行检查和安装）".into())
            }
        }
    }
    for token in &cmd.args {
        collect_script_file(cwd, token, files)
    }
    Ok((cmd, scripts))
}

/// Bind consent to the exact project path, working directories, effective executables,
/// commands, manifests, lockfiles and referenced script files. Never evaluate a script here.
pub fn review(p: &Project, profile: &Profile) -> Result<Review> {
    let root = real_dir(&p.path)?;
    if root != p.path {
        return Err(Fault::outside());
    }
    validate(&root, profile)?;
    let mut hash = Sha256::new();
    hash.update(b"project-peek/approval/v1");
    hash.update(root.as_os_str().as_encoded_bytes());
    hash.update(identity(&root));
    hash.update(serde_json::to_vec(profile).map_err(|_| Fault::invalid("启动方案编码失败"))?);
    let mut files = BTreeSet::new();
    let mut missing = vec![];
    let mut services = vec![];
    for i in layers(profile)?.into_iter().flatten() {
        let s = &profile.services[i];
        let cwd = work_dir(&root, &s.cwd)?;
        hash.update(cwd.as_os_str().as_encoded_bytes());
        hash.update(identity(&cwd));
        for dir in cwd.ancestors().take_while(|d| d.starts_with(&root)) {
            for name in MANIFESTS {
                let path = dir.join(name);
                match path.symlink_metadata() {
                    Ok(_) => {
                        files.insert(path);
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => return Err(Fault::invalid("无法确认项目清单权限")),
                }
            }
        }
        for reference in s.env.values() {
            if let Some(variable) = reference.strip_prefix("env:")
                && env::var_os(variable).is_none()
            {
                missing.push(format!("环境变量 {variable}"));
            }
        }
        let (command, mut scripts) = review_command(
            &s.command(),
            &root,
            &cwd,
            &mut files,
            &mut missing,
            &mut hash,
        )?;
        let stop = if let Some(stop) = &s.stop {
            let (stop, extras) =
                review_command(stop, &root, &cwd, &mut files, &mut missing, &mut hash)?;
            scripts.extend(extras.into_iter().map(|s| format!("停止 · {s}")));
            Some(stop)
        } else {
            None
        };
        services.push(PlanStep {
            name: s.name.clone(),
            cwd,
            command,
            scripts,
            depends_on: s.depends_on.clone(),
            ready: s.ready.clone(),
            stop,
            env: s.env.clone(),
        });
    }
    for path in &files {
        hash_file(path, &root, &mut hash)?
    }
    missing.sort();
    missing.dedup();
    Ok(Review {
        fingerprint: format!("{:x}", hash.finalize()),
        approved: false,
        services,
        inputs: files.into_iter().collect(),
        missing,
        source: if p.manual_profiles {
            "本机自定义方案"
        } else {
            "项目清单及自动识别模板"
        }
        .into(),
    })
}
