use project_peek_core::*;
use project_peek_protocol::*;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};
use tempfile::{TempDir, tempdir};

fn temp() -> (TempDir, PathBuf) {
    let tmp = tempdir().unwrap();
    let root = real_dir(tmp.path()).unwrap();
    (tmp, root)
}
fn write(path: impl AsRef<Path>, content: &str) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap()
}
fn pkg(path: &Path, value: Value) {
    write(path.join("package.json"), &value.to_string())
}

#[test]
fn documented_two_service_profile_loads_in_dependency_order() {
    let (_tmp, root) = temp();
    for folder in ["backend", "frontend"] {
        fs::create_dir(root.join(folder)).unwrap();
    }
    let profiles: Vec<Profile> =
        serde_json::from_str(include_str!("../../../docs/example-profiles.json")).unwrap();
    validate_profiles(&root, &profiles).unwrap();
    let dev = &profiles[0];
    assert_eq!(dev.entry.as_deref(), Some("web"));
    assert_eq!(layers(dev).unwrap(), vec![vec![0], vec![1]]);
    assert!(matches!(
        dev.services[0].ready,
        Readiness::Http {
            port: Some(8080),
            status: Some(200),
            ..
        }
    ));
}

#[test]
fn overlapping_roots_workspaces_missing_permissions_and_duplicate_names() {
    let (_tmp, root) = temp();
    let a = root.join("A/时光 书架");
    let b = root.join("B/时光 书架");
    for path in [&a, &b] {
        pkg(
            path,
            json!({"scripts":{"dev":"touch SHOULD_NOT_EXIST"},"workspaces":["apps/*"]}),
        );
        pkg(&path.join("apps/web"), json!({"name":"internal"}));
        pkg(&path.join("node_modules/unsafe"), json!({}));
        write(
            path.join("README.md"),
            "# 标题\n\n小说阅读器\n支持离线\n\n第二段",
        );
    }
    let (projects, report) = discover(
        &[
            a.join("apps/web"),
            a.clone(),
            root.clone(),
            b.clone(),
            root.join("missing"),
        ],
        |_| (),
    );
    assert_eq!(report.found, 2);
    assert_eq!(report.skipped.len(), 1);
    assert_ne!(projects[0].identity, projects[1].identity);
    for project in projects {
        assert_eq!(project.name, "时光 书架");
        assert!(project.matches("小说 NODE"));
        assert_eq!(project.summary(), "小说阅读器 支持离线");
        assert!(project.stacks.contains(&"Workspace".into()));
        assert!(!project.path.join("SHOULD_NOT_EXIST").exists());
    }
}
#[test]
fn stacks_candidates_and_conflicts() {
    let (_tmp, root) = temp();
    pkg(
        &root,
        json!({"description":"应用说明","packageManager":"pnpm@10","scripts":{"build":"x","dev":"vite","start":"vite preview"}}),
    );
    write(root.join("package-lock.json"), "{}");
    write(root.join("README.md"), "备用说明");
    write(root.join("compose.yaml"), "services: {}");
    let mut project = inspect_project(&root).unwrap();
    assert_eq!(project.profiles.len(), 4);
    assert!(project.profiles.iter().all(|p| p.name.contains('-')));
    assert!(project.stacks.contains(&"Compose".into()));
    assert!(project.hints.iter().any(|h| h.contains("冲突")));
    assert_eq!(project.summary(), "应用说明");
    project.proposed_summary = "AI 建议".into();
    assert_eq!(project.summary(), "应用说明");
    project.ai_summary = "已接受".into();
    project.note = "我写的备注".into();
    assert_eq!(project.summary(), "我写的备注");
}
#[test]
fn templates_and_explicit_generic_registration() {
    let (_tmp, root) = temp();
    assert!(inspect_project(&root).unwrap().profiles.is_empty());
    for (name, manifest, entry) in [
        ("Rust", "Cargo.toml", "src/main.rs"),
        ("Go", "go.mod", "main.go"),
        ("Python", "pyproject.toml", "main.py"),
        ("PHP", "composer.json", "artisan"),
    ] {
        let dir = root.join(name);
        write(dir.join(manifest), "");
        write(dir.join(entry), "");
        let project = inspect_project(&dir).unwrap();
        assert_eq!(project.stacks[0], name);
        assert_eq!(project.profiles.len(), 1);
    }
    write(root.join("Go/cmd/api/main.go"), "");
    assert!(
        inspect_project(&root.join("Go"))
            .unwrap()
            .profiles
            .is_empty()
    );
}

#[test]
fn require_reapproval_after_script_lock_or_profile_change() {
    let (_tmp, root) = temp();
    pkg(
        &root,
        json!({"scripts":{"predev":"echo hello","dev":"node app.js"}}),
    );
    write(root.join("app.js"), "console.log(1)");
    let p = inspect_project(&root).unwrap();
    let mut profile = p.profiles[0].clone();
    let initial = review(&p, &profile).unwrap();
    assert_eq!(initial.services[0].scripts.len(), 2);
    assert!(!initial.approved);
    assert_eq!(
        initial.fingerprint,
        review(&p, &profile).unwrap().fingerprint
    );
    write(root.join("app.js"), "console.log(2)");
    let script = review(&p, &profile).unwrap().fingerprint;
    assert_ne!(initial.fingerprint, script);
    write(root.join("package-lock.json"), "{}");
    let lock = review(&p, &profile).unwrap().fingerprint;
    assert_ne!(script, lock);
    profile.services[0].timeout_secs = 40;
    assert_ne!(lock, review(&p, &profile).unwrap().fingerprint);
    pkg(&root, json!({"scripts":{"dev":"echo changed"}}));
    assert_ne!(lock, review(&p, &p.profiles[0]).unwrap().fingerprint);
}

#[cfg(unix)]
#[test]
fn links_cannot_expand_grant_or_escape_workdir() {
    use std::os::unix::fs::symlink;
    let (_tmp, root) = temp();
    let dir = root.join("allowed");
    let outside = root.join("outside");
    pkg(&outside, json!({}));
    fs::create_dir(&dir).unwrap();
    symlink(&outside, dir.join("link")).unwrap();
    let roots = [dir.clone()];
    assert!(discover(&roots, |_| ()).0.is_empty());
    assert!(work_dir(&dir, Path::new("link")).is_err());
    assert!(work_dir(&dir, Path::new("../outside")).is_err());
    assert!(authorized(&roots, &dir.join("link")).is_err());
    fs::rename(&dir, root.join("previous")).unwrap();
    symlink(&outside, &dir).unwrap();
    assert!(authorized(&roots, &dir).is_err());
    assert!(discover(&roots, |_| ()).0.is_empty());
}

#[test]
fn parallel_layers_cycles_and_web_restrictions() {
    let (_tmp, dir) = temp();
    let mut p:Profile=serde_json::from_value(json!({"name":"dev","services":[
        {"name":"db","program":"db"},
        {"name":"cache","program":"cache"},
        {"name":"api","program":"app","depends_on":["db","cache"]},
        {"name":"web","program":"node","depends_on":["api"],"ready":{"type":"http","path":"/ok","port":8080}}
    ],"entry":"web"})).unwrap();
    assert!(validate(&dir, &p).is_ok());
    assert_eq!(layers(&p).unwrap(), vec![vec![0, 1], vec![2], vec![3]]);
    p.services[0].depends_on.push("web".to_owned());
    assert!(validate(&dir, &p).is_err());
    p.services[0].depends_on.clear();
    p.services[0].env.insert("SECRET".into(), "literal".into());
    assert!(validate(&dir, &p).is_err());
    for url in [
        "file:///Users/test",
        "https://example.com",
        "https://127.0.0.1@evil.invalid",
        "javascript:alert(1)",
        "http://bad@127.0.0.1:80",
        "http://127.0.0.1/?key=123",
    ] {
        assert!(!local_url(url))
    }
    assert!(local_url("http://127.0.0.1:5173"));
    assert!(local_url("https://[::1]:8443/test"));
    assert!(!valid_http_path("//other"));
}

#[test]
fn redact_headers_known_secrets_and_tokens() {
    let redactor = Redactor::new(["secret test".into()]);
    for s in [
        "Authorization: Bearer forbidden",
        "prefix secret test suffix",
        r#"{"api_key":"forbidden"}"#,
        "cookie: session=forbidden",
        "redis://user:forbidden@localhost",
        "token=forbidden",
    ] {
        let output = redactor.line(s);
        assert!(
            !output.contains("forbidden") && !output.contains("secret test"),
            "{output}"
        );
    }
}

#[test]
#[ignore = "writes a 50,000-file SSD benchmark fixture"]
fn sample_500_projects_50000_files() {
    let (_tmp, root) = temp();
    for i in 0..500 {
        let path = root.join(format!("项目 {i:03}"));
        pkg(
            &path,
            json!({"scripts":{"dev":"node test.js"},"description":if i==245{"小说阅读"}else{"开发项目"}}),
        );
        for n in 1..100 {
            write(path.join(format!("file-{n}.js")), "// code")
        }
    }
    for iteration in 1..=2 {
        let start = Instant::now();
        let (projects, scan) = discover(&[root.clone(), root.join("项目 245")], |_| ());
        let elapsed = start.elapsed();
        assert!(scan.skipped.is_empty());
        assert_eq!(projects.len(), 500);
        let start = Instant::now();
        assert_eq!(projects.iter().filter(|p| p.matches("小说")).count(), 1);
        let search = start.elapsed();
        println!("pass {iteration} scan {elapsed:?}, query {search:?}");
        assert!(elapsed.as_secs_f32() < 30. && search.as_secs_f32() < 0.2);
    }
}

#[test]
fn approval_tracks_quoted_script_names_and_changed_inputs() {
    let (_tmp, root) = temp();
    pkg(
        &root,
        json!({"scripts":{
            "dev": "node \"脚本 目录/启动 项目.js\" --config=config.toml",
            "predev": "./check"
        }}),
    );
    let inputs = ["脚本 目录/启动 项目.js", "config.toml", "check"];
    for path in inputs {
        write(root.join(path), "original");
    }
    let p = inspect_project(&root).unwrap();
    let check = || review(&p, &p.profiles[0]).unwrap();
    let mut before = check();
    for path in inputs {
        assert!(before.inputs.contains(&root.join(path)));
        write(root.join(path), "changed");
        let after = check();
        assert_ne!(before.fingerprint, after.fingerprint);
        before = after;
    }
}

#[test]
fn declared_workspace_members_and_exclusions_are_respected() {
    let (_tmp, root) = temp();
    for manifest in [
        "packages: ['apps/*', '!apps/private']",
        "packages:\n- 'apps/*'\n- '!apps/private'\n# ignored\nonlyBuiltDependencies:\n  - apps/private",
        "packages:\n  - 'apps/*'\n  - '!apps/private'",
    ] {
        write(root.join("pnpm-workspace.yaml"), manifest);
        for sub in [
            "apps/first",
            "apps/second",
            "apps/private",
            ".playwright-cli/hidden",
        ] {
            pkg(&root.join(sub), json!({}));
        }
        let (projects, _) = discover(std::slice::from_ref(&root), |_| {});
        assert_eq!(projects.len(), 2, "{manifest}");
        assert!(projects.iter().any(|p| p.name == "private"));
        assert!(projects.iter().any(|p| p.path == root));
    }
    let (_tmp, rust) = temp();
    write(
        rust.join("Cargo.toml"),
        "[workspace]\nmembers=['crates/*']\nexclude=['crates/standalone']",
    );
    for name in ["library", "standalone"] {
        write(
            rust.join("crates").join(name).join("Cargo.toml"),
            "[package]",
        );
    }
    let (projects, _) = discover(&[rust], |_| {});
    assert_eq!(projects.len(), 2);
    assert!(projects.iter().any(|p| p.name == "standalone"));
}
