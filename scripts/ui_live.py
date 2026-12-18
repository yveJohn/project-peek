"""Run the actual desktop against a daemon and an independent stdio client.

Only the last OS URL dispatch is recorded instead of opening a browser. Test
instrumentation is available exclusively in debug builds with the driver.
"""
from pathlib import Path
import socket
import tempfile
from e2e import TestApp, eventually, get, node_fixture, service
from ui_smoke import Driver


def live(app):
    app.start()
    ui = Driver(app.home, demo=False)

    def find(name):
        return [e for e in ui.send("find label:" + name)["elements"] if e["visible"]]

    def click(name):
        eventually(lambda: find(name), 5)
        ui.send("click label:" + name)
        ui.send("frame 2")

    try:
        ui.windows(1)
        eventually(lambda: find("选择开发目录") and not find("选择开发目录")[0]["disabled"])
        ui.shot("welcome")
        app.rpc("enable_mcp", enabled=True)
        who = app.grant("test", register=True, control=True)
        client = app.client("stdio-ui", who)
        project = node_fixture(app.root / "Moonbook")
        p = client.tool("register_project", path=str(project), summary="小说书架")
        pid = p["project_id"]
        click("启动并访问")
        eventually(lambda: find("信任并启动"))
        ui.shot("approve")
        assert not (project / "starts.txt").exists()
        click("信任并启动")
        eventually(lambda: (app.home / "test-visits").exists())
        ui.send("wait 600")
        ready = client.tool("get_status", project_id=pid)
        assert (app.home / "test-visits").read_text().splitlines() == [ready["url"]]
        assert get(ready["url"]) == b"peek-test"
        ui.shot("ready")
        click("日志")
        ui.send("wait 200")
        ui.shot("live-logs")
        click("清空该次服务日志")
        ui.send("wait 250")
        ui.shot("confirm-logs")
        click("取消")
        ui.send("wait 250")
        assert app.rpc("logs", run_id=ready["run_id"], service="web", lines=10)
        click("清空该次服务日志")
        ui.send("wait 250")
        click("确认清空")
        eventually(lambda: not app.rpc("logs", run_id=ready["run_id"], service="web", lines=10))
        ui.send("wait 250")
        click("概览")
        ui.shot("overview")
        click("确认使用")
        ui.send("scroll 930 489 0 -750")
        ui.send("frame 4")
        targets = eventually(lambda: [e for e in find("收藏") if e["bounds"]["x"] > 660])
        button = targets[-1]["bounds"]
        ui.send(f'click {button["x"] + 10} {button["y"] + 10}')
        eventually(lambda: app.rpc("snapshot")["projects"][0]["favorite"])
        # The auto-discovered dev script can disappear while its process is
        # still serving requests. Closing the drawer must not orphan controls.
        click("关闭")
        manifest = project / "package.json"
        original = manifest.read_bytes()
        manifest.write_text('{"scripts":{"start":"node server.js"}}', encoding="utf-8")
        eventually(lambda: app.rpc("snapshot")["projects"][0]["profiles"][0]["name"] == "start")
        ui.send("wait 300")
        ui.send("click 355 202")
        ui.send("frame 3")
        assert get(ready["url"]) == b"peek-test"
        assert not find("重启")
        click("全部停止")
        eventually(lambda: client.tool("get_status", project_id=pid)["state"] == "stopped")
        click("关闭")
        manifest.write_bytes(original)
        eventually(lambda: app.rpc("snapshot")["projects"][0]["profiles"][0]["name"] == "dev")
        ui.send("wait 300")
        ui.send("click 355 202")
        ui.send("frame 3")
        print("PASS  active run can still be stopped from a reopened drawer after its script disappears", flush=True)
        click("编辑配置")
        ui.shot("editor")
        ui.send("scroll 970 525 0 -750")
        ui.send("frame 3")
        ui.shot("editor-bottom")
        click("保存启动配置")
        eventually(lambda: app.rpc("snapshot")["projects"][0]["manual_profiles"])
        click("关闭")
        ui.send("click 74 672")
        ui.send("frame 4")
        ui.shot("roots")
        ui.send("click 84 709")
        ui.send("frame 4")
        ui.shot("settings")
        click("测试连接")
        ui.send("wait 500")
        assert any(a["action"] == "list_projects" and a["result"] == "OK" for a in app.rpc("snapshot")["audit"])
        click("撤销接入")
        ui.send("wait 250")
        click("确认撤销")
        eventually(lambda: not app.rpc("snapshot")["grants"])
        client.tool("list_projects", expect="PERMISSION_DENIED")
        ui.send("wait 350")
        ui.send("scroll 588 554 0 -2700")
        ui.send("frame 3")
        ui.shot("audit")
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            sock.listen()
            port = sock.getsockname()[1]
            app.save(pid, [
                dict(service("web", args=["server.js"], depends=["api"]), cwd="."),
                dict(service("api", args=["server.js", str(port)], port=port), cwd="."),
            ])
            app.approve(pid)
            ui.send("click 84 110")
            ui.send("wait 350")
            click("启动并访问")
            eventually(lambda: find("保存启动配置") or find("添加服务"))
            ui.send("wait 300")
            ui.shot("port-conflict")
            assert any(v.get("value") == str(port) for v in ui.send("find role:textinput")["elements"])
            assert (project / "starts.txt").read_text() == "started\n"
            assert len((app.home / "test-visits").read_text().splitlines()) == 1
        print("PASS  live project, approval, one URL, log confirmation, favorite, stop, profile, MCP revoke, port editor")
        click("关闭")
        eventually(lambda: find("启动并访问"))
        # Only the open desktop can bootstrap the replacement daemon. The raw
        # test IPC client never spawns one in wait_started().
        app.daemon.kill()
        app.daemon.wait(timeout=6)
        app.wait_started()
        app.rpc("edit", project_id=pid, patch={"archived": True})
        eventually(lambda: not find("启动并访问"))
        app.rpc("edit", project_id=pid, patch={"archived": False})
        eventually(lambda: any(not v["disabled"] for v in find("启动并访问")))
        snapshot = app.rpc("snapshot")
        assert snapshot["projects"][0]["favorite"] and not snapshot["grants"]
        assert not any(r["state"] == "ready" for r in snapshot["runs"])
        assert (project / "starts.txt").read_text() == "started\n"
        assert len((app.home / "test-visits").read_text().splitlines()) == 1
        print("PASS  live desktop restarted a lost daemon and resumed updates with no extra start or visit")
    except BaseException:
        ui.shot("failure")
        raise
    finally:
        ui.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="peek-live-") as tmp:
        instance = TestApp(Path(tmp).resolve())
        try:
            live(instance)
        finally:
            instance.close()
