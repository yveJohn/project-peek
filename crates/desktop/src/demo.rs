//! Deterministic, opt-in rendering fixture. No IPC, filesystem scans or project commands.
use project_peek_protocol::*;
pub fn snapshot() -> Snapshot {
    let mut data = Snapshot::default();
    let projects = [
        ("Moonbook", "小说阅读器与个人书架", "Vue", "TypeScript"),
        ("Atlas", "团队地图与路线规划", "Go", "React"),
        ("Mint Studio", "音频剪辑与波形预览", "Rust", "GPUI"),
        ("Orbit API", "面向移动端的授权服务", "Go", "SQLite"),
        ("Paper Trail", "收集链接和阅读笔记", "Python", "FastAPI"),
        ("Lumen", "摄影作品展示站", "Next.js", "TypeScript"),
        ("Tide", "潮汐与沿海天气预报", "Vue", "Node.js"),
        ("Kite", "协作式白板", "React", "Vite"),
        ("Soundbox", "本地音乐与播客管理", "Rust", "Tauri"),
        ("Moss", "植物生长观察日记", "PHP", "Laravel"),
    ];
    for i in 0..500 {
        let (base_name, description, stack, other) = projects[i % projects.len()];
        let name = if i < 10 {
            base_name.into()
        } else {
            format!("{base_name} {}", i / 10 + 1)
        };
        let id = format!("demo-{i}");
        let project = Project {
            project_id: id.clone(),
            path: format!("~/Developer/Playground/{name}").into(),
            name,
            description: description.into(),
            stacks: vec![stack.into(), other.into()],
            favorite: i % 5 == 0,
            archived: i % 17 == 16,
            profiles: vec![Profile {
                name: "dev".into(),
                entry: Some("web".into()),
                ..Default::default()
            }],
            last_opened: Some(now() - i as u64 * 1799 - 240),
            ..Default::default()
        };
        data.projects.push(project);
        if i % 21 == 0 || i == 3 {
            data.runs.push(Run {
                project_id: id,
                profile: "dev".into(),
                run_id: format!("preview-{i}"),
                state: State::Ready,
                url: Some(format!("http://127.0.0.1:{}", 5173 + i)),
                services: vec![Instance {
                    name: "web".into(),
                    state: State::Ready,
                    ..Default::default()
                }],
                ..Default::default()
            });
        }
    }
    data.scan.finished_at = Some(now());
    data
}
