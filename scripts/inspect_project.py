"""Inspect a user-selected project in a temporary index. Never authorize or start it."""
import argparse
import hashlib
from pathlib import Path
import tempfile

from e2e import TestApp, eventually


def inspect(app, root, preview):
    manifests = [p for p in root.iterdir() if p.name in {
        "package.json", "package-lock.json", "pnpm-lock.yaml", "README.md", "Cargo.toml", "Cargo.lock"
    } and p.is_file() and not p.is_symlink()]

    def hashes():
        return {p: hashlib.sha256(p.read_bytes()).digest() for p in manifests}

    before = hashes()
    app.start()
    app.rpc("scan", roots=[str(root)])
    eventually(lambda: not app.rpc("snapshot")["scan"]["running"], 36)
    snapshot = app.rpc("snapshot")
    projects = snapshot["projects"]
    print(f'Scan: {len(projects)} projects, {snapshot["scan"]["examined"]} directories')
    project = next((p for p in projects if Path(p["path"]) == root), None)
    if not project:
        project = app.rpc("add", path=str(root))
    print(project["name"], " · ".join(project["stacks"]), project["description"][:100])
    for profile in project["profiles"]:
        print(profile["name"], [(s["program"], s["args"]) for s in profile["services"]])
        review = app.rpc("review", project_id=project["project_id"], profile=profile["name"])
        assert not review["approved"]
        print("requires approval, missing:", review["missing"])
    if preview:
        from ui_smoke import Driver
        ui = Driver(app.home, demo=False)
        try:
            ui.windows(1)
            ui.send("wait 480")
            ui.shot("local-project")
            ui.send("click 359 202")
            ui.send("frame 4")
            ui.shot("local-detail")
            ui.send("click label:启动方案")
            ui.send("wait 420")
            ui.shot("local-plan")
        finally:
            ui.close()
    assert before == hashes()
    assert not app.rpc("snapshot")["runs"] and not snapshot["mcp_enabled"]
    print("PASS  manifests unchanged, no approvals or runs, MCP disabled")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--preview", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="peek-ro-") as tmp:
        instance = TestApp(Path(tmp).resolve())
        try:
            inspect(instance, args.directory.resolve(strict=True), args.preview)
        finally:
            instance.close()
