"""Exercise full scan, live GPUI under log load, activation and desktop loss.

Pass --browser for an additional real default-browser visit to the local test page.
"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from time import perf_counter
from urllib.parse import urlsplit

from e2e import TestApp, closed, eventually, get, service, unused_port
from ui_smoke import Driver


def prepare(app):
    folders = []
    for n in range(500):
        folder = app.root / ("Moonbook" if n == 0 else f"archive {n:03d}")
        folder.mkdir()
        manifest = {"description": "小说与书架" if n == 0 else f"项目 {n}",
                    "scripts": {"dev": "node never-run.js"}}
        (folder / "package.json").write_text(json.dumps(manifest), encoding="utf-8")
        (folder / "never-run.js").write_text("require('node:fs').writeFileSync('executed','bad')")
        for i in range(2, 100):
            (folder / f"{i}.js").touch()
        folders.append(folder)
    ignored = app.root / "node_modules"
    ignored.mkdir()
    (ignored / "package.json").write_text("{}")
    app.start()
    blocked = app.root / "no-access"
    blocked.mkdir()
    (blocked / "package.json").write_text("{}")
    deny_sid = None
    try:
        if os.name == "nt":
            # Scope the deny ACE to listing this new disposable folder only.
            # The owner can still undo it even if an assertion fails.
            system = Path(os.environ["SystemRoot"]) / "System32"
            identity = subprocess.check_output([system / "whoami.exe", "/user", "/fo", "csv", "/nh"])
            sid = "*" + re.search(rb"S-1-[0-9-]+", identity).group().decode("ascii")
            subprocess.run([system / "icacls.exe", blocked, "/deny", sid + ":(RD)"], check=True)
            deny_sid = sid
        else:
            blocked.chmod(0)
        try:
            list(blocked.iterdir())
        except PermissionError:
            pass
        else:
            raise AssertionError("Permission fixture is readable. Run as a regular user.")
        timings = []
        for _ in range(2):
            start = perf_counter()
            app.rpc("scan", roots=[str(app.root), str(folders[0])])
            eventually(lambda: not app.rpc("snapshot")["scan"]["running"], 36)
            data = app.rpc("snapshot")
            elapsed = perf_counter() - start
            assert elapsed < 30, elapsed
            assert len(data["projects"]) == 500
            assert any("no-access" in line for line in data["scan"]["skipped"])
            assert not any((p / "executed").exists() for p in folders)
            timings.append(round(elapsed, 3))
        print(f"PASS  scan and rescan, including IPC and SQLite: {timings} s, 500 projects / 50000 files", flush=True)
    finally:
        if deny_sid:
            subprocess.run([system / "icacls.exe", blocked, "/remove:d", deny_sid], check=True)
        elif os.name != "nt" and blocked.exists():
            blocked.chmod(0o700)
    return folders[0], next(p["project_id"] for p in data["projects"] if p["name"] == "Moonbook")


def exercise(app, project, pid, browser):
    app.rpc("enable_mcp", enabled=True)
    client = app.client("isolation", app.grant("isolation", control=True, logs=True))
    port = unused_port()
    (project / "api").mkdir()
    (project / "web").mkdir()
    (project / "api/server.js").write_text("""
let ready = false;
require('node:http').createServer((req,res)=>{
  if(!ready) res.statusCode=503;
  else require('node:fs').writeFileSync('../api.ready','ready');
  res.end('api');
}).listen(Number(process.argv[2]),'127.0.0.1');
setTimeout(()=>ready=true, 480);
""")
    (project / "web/server.js").write_text("""
const fs = require('node:fs');
if(!fs.existsSync('../api.ready')) process.exit(7);
fs.appendFileSync('../starts','x');
require('node:http').createServer((req,res)=>{
  if(req.url==='/' && req.headers.accept?.includes('text/html')) {
    fs.appendFileSync('../documents','x');
    res.writeHead(200,{'content-type':'text/html;charset=UTF-8','cache-control':'no-store'});
    return res.end('<!doctype html><title>Project Peek · 测试完成</title><body style="background:#f6f8f8;color:#202b2b;font:17px system-ui;margin:12%"><h1>Project Peek</h1><p>本地双服务访问成功，可以关闭这个测试标签页。</p></body>');
  }
  res.end('live');
}).listen(0,'127.0.0.1');
let i = 0;
setInterval(()=>{for(let j=0;j<50;j++) console.log('ping '+(i++));},25);
""", encoding="utf-8")
    app.save(pid, [service("api", args=["server.js", str(port)], port=port),
                   service("web", args=["server.js"], depends=["api"])])
    app.approve(pid)
    ui = Driver(app.home, demo=False)

    def visible(label):
        return [e for e in ui.send("find label:" + label)["elements"] if e["visible"] and not e["disabled"]]

    def search():
        ui.windows(1)
        eventually(lambda: visible("添加项目"))
        ui.send("key secondary-k")
        start = perf_counter()
        ui.send("type 小说")
        ui.send("frame 2")
        elapsed = (perf_counter() - start) * 1000
        assert ui.send("find role:textinput")["elements"][0]["value"] == "小说"
        print(f"GPUI  query input + two frames {elapsed:.1f} ms", flush=True)
        return elapsed

    try:
        elapsed = search()
        assert len(visible("启动并访问")) == 1
        assert elapsed < 200
        ui.send("click label:启动并访问")
        visits = app.home / "test-visits"
        eventually(lambda: visits.exists())
        run = client.tool("get_status", project_id=pid)
        url = run["url"]
        assert run["state"] == "ready" and get(url) == b"live"
        if browser:
            eventually(lambda: (project / "documents").exists())
            print(f"Browser opened {url}", flush=True)
        assert (project / "starts").read_text() == "x"
        rid = run["run_id"]
        if sys.platform == "darwin":
            click = app.home / "test-tray-click"
            receipt = click.with_suffix(".result")
            windows = set()
            for _ in range(10):
                ui.send("key secondary-w")
                ui.windows(0)
                receipt.unlink(missing_ok=True)
                click.touch()
                ui.windows(1)
                windows.add(receipt.read_text())
                assert get(url) == b"live"
                assert client.tool("get_status", project_id=pid)["run_id"] == rid
            assert len(windows) == 1, windows
            print("PASS  10 AppKit clicks on the same native status item, one window, uninterrupted run", flush=True)
        for _ in range(10):
            ui.send("key secondary-w")
            ui.windows(0)
            subprocess.run(ui.args, timeout=7, check=True, env=ui.env, stdin=subprocess.DEVNULL)
            ui.windows(1)
            assert get(url) == b"live"
        ui.send("click 355 202")
        ui.send("frame 3")
        ui.send("click label:日志")
        ui.send("wait 480")
        ui.send("click label:web")
        ui.send("wait 500")
        ui.send("scroll 940 505 0 480")
        ui.send("frame 3")
        assert visible("跟随")
        fields = ui.send("find role:textinput")["elements"]
        field = next(v["bounds"] for v in fields if v["visible"] and v["bounds"]["x"] > 660)
        ui.send(f'click {field["x"]+40} {field["y"]+10}')
        ui.send("type ping 1")
        ui.send("frame 2")
        assert any(v["value"] == "ping 1" for v in ui.send("find role:textinput")["elements"])
        ui.shot("load")
        latest = client.tool("get_logs", run_id=rid, service="web", lines=5)["lines"]
        assert len(latest) == 5 and int(latest[-1].split()[-1]) > 1000
        ui.process.kill()
        ui.process.wait(timeout=5)
        assert client.tool("get_status", project_id=pid)["run_id"] == rid
        assert get(url) == b"live"
        ui = Driver(app.home, demo=False)
        assert search() < 200
        assert len(visible("访问")) == 1
        assert visits.read_text().splitlines() == [url]
        if browser:
            assert (project / "documents").read_text() == "x"
        assert (project / "starts").read_text() == "x"
        client.tool("stop_project", run_id=rid)
        eventually(lambda: closed(port) and closed(urlsplit(url).port))
        print("PASS  one desktop click, HTTP dependency order, 10 reopens, live log search and scroll, "
              "desktop crash and restart, no second URL dispatch, both ports released", flush=True)
    except BaseException:
        if ui.process.poll() is None:
            ui.shot("stress-failure")
        raise
    finally:
        ui.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    os.environ["PEEK_TEST_BROWSER"] = "1" if args.browser else "0"
    with tempfile.TemporaryDirectory(prefix="peek-stress-") as tmp:
        instance = TestApp(Path(tmp).resolve())
        try:
            exercise(instance, *prepare(instance), args.browser)
        finally:
            instance.close()
