"""End-to-end checks using isolated desktop IPC, real rmcp stdio and local Node fixtures."""
import concurrent.futures
import contextlib
import hashlib
import json
import os
from pathlib import Path
import queue
import secrets
import shutil
import socket
import struct
import subprocess
import tempfile
import threading
import time
import urllib.request
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
BIN = Path(os.environ.get("PEEK_TEST_BIN", ROOT / "target" / "debug")).resolve()
SUFFIX = ".exe" if os.name == "nt" else ""
DAEMON = BIN / ("project-peek-daemon" + SUFFIX)
ADAPTER = BIN / ("project-peek-mcp" + SUFFIX)
TOOLS = {"list_projects", "register_project", "get_project", "start_project",
         "get_status", "get_logs", "stop_project"}


def eventually(probe, seconds=12):
    end = time.monotonic() + seconds
    while True:
        value = probe()
        if value:
            return value
        if time.monotonic() > end:
            raise AssertionError(f"Timed out waiting for {probe}")
        time.sleep(.12)


def unused_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def closed(port):
    with socket.socket() as sock:
        sock.settimeout(.25)
        return sock.connect_ex(("127.0.0.1", port)) != 0


def read_exact(stream, size):
    result = bytearray()
    while len(result) < size:
        part = stream.read(size - len(result))
        if not part:
            raise IOError("Unexpected IPC EOF")
        result += part
    return bytes(result)


class TestApp:
    def __init__(self, tmp):
        self.home = tmp / "data"
        # On Windows let the native program create its private DACL.
        if os.name != "nt":
            self.home.mkdir(mode=0o700)
        self.root = tmp / "开发 项目"
        self.root.mkdir()
        self.secret = secrets.token_hex(24)
        self.env = dict(os.environ, PROJECT_PEEK_HOME=str(self.home), PEEK_FIXTURE_KEY=self.secret)
        self.daemon = None
        self.clients = []
        self.session = contextlib.ExitStack()

    @contextlib.contextmanager
    def stream(self):
        digest = hashlib.sha256(str(self.home).encode()).hexdigest()
        if os.name == "nt":
            with open(r"\\.\pipe\project-peek-" + digest[:32], "r+b", buffering=0) as pipe:
                yield pipe
        else:
            endpoint = self.home / "peek.sock"
            if len(bytes(endpoint)) >= 100:
                endpoint = Path(f"/tmp/peek-{os.getuid()}-{digest[:24]}/peek.sock")
            with socket.socket(socket.AF_UNIX) as sock:
                sock.settimeout(35)
                sock.connect(str(endpoint))
                with sock.makefile("rwb", buffering=0) as f:
                    yield f

    def rpc(self, action, expect=None, credential=None, **data):
        with self.stream() as stream:
            version = read_exact(stream, 2)
            assert version == b"\x00\x01"
            stream.write(version)
            key = credential or (self.home / "desktop.key").read_text()
            payload = json.dumps({"credential": key, "request": dict(data, action=action)}).encode()
            stream.write(struct.pack(">I", len(payload)) + payload)
            length, = struct.unpack(">I", read_exact(stream, 4))
            result = json.loads(read_exact(stream, length))
        if expect:
            assert result.get("Err", {}).get("code") == expect, (action, expect, result)
            return result["Err"]
        assert "Ok" in result, (action, result)
        return result["Ok"]

    def start(self):
        self.daemon = subprocess.Popen([DAEMON], env=self.env, cwd=self.home.parent)
        self.wait_started()

    def wait_started(self):
        def ready():
            try:
                return self.rpc("ping")
            except (OSError, FileNotFoundError):
                return False
        eventually(ready)

    def grant(self, name, **flags):
        return self.rpc("grant", name=name, roots=[str(self.root)], permissions=flags)["grant_id"]

    def client(self, name, grant):
        client = Mcp(self, name, grant)
        self.clients.append(client)
        return client

    def save(self, project_id, services, entry="web", name="dev"):
        profile = dict(name=name, entry=entry, services=services)
        self.rpc("save_profiles", project_id=project_id, profiles=[profile])

    def approve(self, project_id, profile="dev"):
        args = dict(project_id=project_id, profile=profile)
        review = self.rpc("review", **args)
        assert not review["missing"], review
        self.rpc("approve", fingerprint=review["fingerprint"], **args)
        return args

    def wait_run(self, run_id, states=("ready",)):
        def check():
            run = next(r for r in self.rpc("snapshot")["runs"] if r["run_id"] == run_id)
            if run["state"] in states:
                return run
            if run["state"] in ("failed", "stopped"):
                lines = self.rpc("logs", run_id=run_id, service=run["services"][-1]["name"], lines=6)
                raise AssertionError((run, lines))
        return eventually(check, 16)

    def close(self):
        for client in self.clients:
            client.close()
        try:
            self.rpc("shutdown", stop_services=True)
        except OSError:
            pass
        if self.daemon:
            try:
                self.daemon.wait(timeout=20)
            except subprocess.TimeoutExpired:
                self.daemon.kill()
                self.daemon.wait()
                raise
        self.session.close()


class Mcp:
    def __init__(self, app, name, grant):
        self.counter = 0
        self.process = subprocess.Popen([ADAPTER, "--grant", grant], env=app.env, cwd=app.home,
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        text=True, encoding="utf-8")
        self.lines = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()
        self.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                  "clientInfo": {"name": name, "version": "1.0"}})
        self.send("notifications/initialized", {}, False)
        tools = self.send("tools/list", {})["result"]["tools"]
        assert {t["name"] for t in tools} == TOOLS
        assert all(t["inputSchema"]["additionalProperties"] is False for t in tools)

    def read(self):
        for line in self.process.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def send(self, method, params, wait=True):
        request = dict(jsonrpc="2.0", method=method, params=params)
        if wait:
            self.counter += 1
            request["id"] = self.counter
        print(json.dumps(request), file=self.process.stdin, flush=True)
        if wait:
            line = self.lines.get(timeout=36)
            assert line, "MCP closed the connection"
            result = json.loads(line)
            assert result["id"] == self.counter, result
            return result

    def tool(self, name, expect=None, **kwargs):
        reply = self.send("tools/call", {"name": name, "arguments": kwargs})
        result = reply["result"]
        value = result.get("structuredContent")
        if value is None:
            value = json.loads(result["content"][0]["text"])
        if expect:
            assert result.get("isError") and value["code"] == expect, (name, reply)
            assert value["message"] and value["next_action"]
        else:
            assert not result.get("isError"), (name, reply)
        return value

    def close(self):
        if self.process.poll() is None:
            self.process.stdin.close()
            self.process.wait(timeout=5)


def get(url):
    return urllib.request.build_opener(urllib.request.ProxyHandler({})).open(url, timeout=2).read()


def node_fixture(path):
    path.mkdir(exist_ok=True)
    (path / "package.json").write_text(json.dumps({
        "name": "fixture", "scripts": {"dev": "node server.js"},
        "description": "小说演示站"
    }), encoding="utf-8")
    (path / "server.js").write_text("""
const fs = require("node:fs");
fs.appendFileSync("starts.txt", "started\\n");
console.log("https://example.invalid/bad");
console.log("Authorization: Bearer never-return-this");
require("node:http").createServer((req,res)=>res.end("peek-test"))
  .listen(0, "127.0.0.1");
""", encoding="utf-8")
    return path


def single_service(app):
    assert not app.rpc("snapshot")["mcp_enabled"]
    path = node_fixture(app.root / "月光 书架")
    full = app.grant("Codex", register=True, control=True, logs=True)
    limited = app.grant("Claude Code", control=True)
    a = app.client("codex-test", full)
    b = app.client("claude-test", limited)
    a.tool("list_projects", expect="PERMISSION_DENIED")
    app.rpc("enable_mcp", enabled=True)
    key = (app.home / "access" / limited).read_text()
    app.rpc("snapshot", credential=key, expect="PERMISSION_DENIED")
    a.tool("register_project", path=str(app.home), expect="OUTSIDE_ROOT")
    b.tool("register_project", path=str(path), expect="PERMISSION_DENIED")
    link = app.root / "link"
    if os.name == "nt":
        # A local junction does not require Developer Mode or administrator rights.
        subprocess.run(["cmd.exe", "/d", "/c", "mklink", "/J", str(link), str(app.home)],
                       check=True, stdout=subprocess.DEVNULL)
    else:
        link.symlink_to(app.home, target_is_directory=True)
    a.tool("register_project", path=str(link), expect="OUTSIDE_ROOT")
    item = a.tool("register_project", path=str(path), summary="AI 建议的用途")
    pid = item["project_id"]
    assert item["approval_required"]
    assert a.tool("register_project", path=str(path))["project_id"] == pid
    args = dict(project_id=pid, profile="dev")
    a.tool("start_project", **args, expect="APPROVAL_REQUIRED")
    invalid = a.send("tools/call", {"name": "start_project", "arguments": dict(args, program="echo")})
    assert "error" in invalid or invalid.get("result", {}).get("isError")
    assert not (path / "starts.txt").exists()
    assert app.rpc("snapshot")["projects"][0]["proposed_summary"] == "AI 建议的用途"
    app.approve(pid)
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        calls = [pool.submit(app.rpc, "start", **args),
                 pool.submit(a.tool, "start_project", **args), pool.submit(b.tool, "start_project", **args)]
        runs = [task.result() for task in calls]
    assert len({r["run_id"] for r in runs}) == 1 and sum(r["reused"] for r in runs) == 2, runs
    rid = runs[0]["run_id"]
    ready = app.wait_run(rid)
    address = ready["url"]
    assert address.startswith("http://127.0.0.1:")
    assert app.rpc("visit", run_id=rid) == address
    for client in [a, b]:
        assert client.tool("get_status", project_id=pid, run_id=rid)["url"] == address
    assert get(address) == b"peek-test"
    assert (path / "starts.txt").read_text().count("started") == 1
    logs = eventually(lambda: a.tool("get_logs", run_id=rid, service="web", lines=900)["lines"])
    assert "never-return-this" not in str(logs) and "example.invalid" in str(logs), logs
    b.tool("get_logs", run_id=rid, service="web", expect="PERMISSION_DENIED")
    app.rpc("revoke", grant_id=limited)
    b.tool("list_projects", expect="PERMISSION_DENIED")
    a.close()
    b.close()
    assert get(address) == b"peek-test"
    c = app.client("codex-return", full)
    for _ in range(2):
        assert c.tool("stop_project", run_id=rid)["state"] == "stopped"
    eventually(lambda: closed(urlsplit(address).port))
    (path / "server.js").write_text("throw new Error('changed')")
    c.tool("start_project", **args, expect="APPROVAL_REQUIRED")
    assert (path / "starts.txt").read_text().count("started") == 1
    assert len(app.rpc("snapshot")["audit"]) >= 8
    print("PASS  MCP 7 tools, rejection & revocation, three callers, one npm process tree, URL, redaction, repeat stop", flush=True)
    return pid, c


def service(name, program="node", args=None, port=None, path="/", depends=None, **extra):
    return dict(name=name, program=program, args=args or [], cwd=name,
                depends_on=depends or [], timeout_secs=6,
                ready=dict(type="http", port=port, path=path, status=200), **extra)


def two_services(app, pid, client):
    path = Path(app.rpc("snapshot")["projects"][0]["path"])
    api = path / "api"
    web = path / "web"
    api.mkdir()
    web.mkdir()
    api_port = unused_port()
    shutdown = """
const service = require('node:path').basename(process.cwd());
function finish() {
  fs.appendFileSync('../stops.txt', service + ' ');
  fs.writeFileSync('stop.done', '1');
  process.exit(0);
}
process.on(process.platform === 'win32' ? 'SIGBREAK' : 'SIGTERM', finish);
setInterval(() => { if (fs.existsSync('stop.request')) finish(); }, 20);
"""
    for folder in (api, web):
        (folder / "stop.js").write_text("""
const fs = require('node:fs');
const name = require('node:path').basename(process.cwd());
fs.appendFileSync('../hooks.txt', name + ' ');
fs.writeFileSync('stop.request', '1');
setInterval(() => { if (fs.existsSync('stop.done')) process.exit(0); }, 20);
""")
    (api / "server.js").write_text("""
const fs = require("node:fs");
let ready = false;
require("node:http").createServer((req,res)=>{
  if (req.url !== "/health" || !ready) { res.statusCode=503; return res.end(); }
  fs.writeFileSync("../api.ready", "yes");
  res.end("ok");
}).listen(Number(process.argv[2]), "127.0.0.1");
setTimeout(()=>ready=true, 550);
""" + shutdown)
    (web / "server.js").write_text("""
const fs = require("node:fs");
if (!fs.existsSync("../api.ready")) process.exit(33);
console.log("http://127.0.0.1:1/DO_NOT_VISIT");
for(let i=0;i<340;i++) console.log("record "+i+" "+process.env.SAMPLE);
require("node:http").createServer((req,res)=>res.end("web")).listen(0, "127.0.0.1");
""" + shutdown)
    profile = [service("web", args=["server.js"], depends=["api"], env={"SAMPLE": "env:PEEK_FIXTURE_KEY"}),
               service("api", args=["server.js", str(api_port)], port=api_port, path="/health")]
    # Explicit stop commands give the same observable graceful protocol on
    # Windows and macOS. Other cases exercise process-group/job cleanup.
    hooks = [dict(s, stop={"program": "node", "args": ["stop.js"]}) for s in profile]
    app.save(pid, hooks)
    args = app.approve(pid)
    run = client.tool("start_project", **args)
    ready = app.wait_run(run["run_id"])
    assert get(ready["url"]) == b"web"
    assert all(item["state"] == "ready" for item in ready["services"])
    logs = client.tool("get_logs", run_id=run["run_id"], service="web", lines=500)
    assert len(logs["lines"]) == 200, len(logs["lines"])
    assert app.secret not in json.dumps(logs)
    assert app.secret not in json.dumps(client.tool("get_project", project_id=pid))
    assert all(app.secret.encode() not in file.read_bytes() for file in (app.home / "logs").iterdir())
    app.rpc("clear_logs", run_id=run["run_id"], service="web")
    assert not app.rpc("logs", run_id=run["run_id"], service="web", lines=5)
    app.rpc("edit", project_id=pid, patch=dict(archived=True))
    stopped = app.rpc("stop", run_id=run["run_id"])
    assert stopped["state"] == "stopped"
    eventually(lambda: closed(api_port) and closed(urlsplit(ready["url"]).port))
    assert (path / "hooks.txt").read_text() == "web api "
    assert (path / "stops.txt").read_text() == "web api "
    for folder in (api, web):
        (folder / "stop.request").unlink()
        (folder / "stop.done").unlink()
    app.rpc("edit", project_id=pid, patch=dict(archived=False))
    print("PASS  dependency order, HTTP 503 to 200, ownership, per-service logs bounded to 200, reverse stop", flush=True)

    # Repeat without hooks to exercise the native stop path separately.
    (path / "api.ready").unlink()
    app.save(pid, profile)
    args = app.approve(pid)
    run = client.tool("start_project", **args)
    ready = app.wait_run(run["run_id"])
    assert get(ready["url"]) == b"web"
    assert app.rpc("stop", run_id=run["run_id"])["state"] == "stopped"
    eventually(lambda: closed(api_port) and closed(urlsplit(ready["url"]).port))
    assert (path / "hooks.txt").read_text() == "web api "
    if os.name == "nt":
        # An unattached Windows console can fall back to owned Job termination.
        print("Windows native exit markers:", (path / "stops.txt").read_text()[8:], flush=True)
    else:
        assert (path / "stops.txt").read_text() == "web api web api "
    print("PASS  no-hook native stop released both listeners", flush=True)

    with socket.socket() as sock:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind(("127.0.0.1", api_port))
        sock.listen()
        conflict = client.tool("start_project", **args, expect="PORT_IN_USE")
        assert conflict["service"] == "api"
        assert not closed(api_port)
    missing = [service("web", program="no-such-runtime-peek-test")]
    app.save(pid, missing)
    review = app.rpc("review", **args)
    assert review["missing"]
    app.rpc("approve", **args, fingerprint=review["fingerprint"])
    client.tool("start_project", **args, expect="DEPENDENCY_MISSING")
    client.tool("start_project", project_id=pid, profile="no-profile", expect="PROFILE_MISSING")
    profile[0]["timeout_secs"] = 1
    profile[0]["args"] = ["-e", "setInterval(()=>{},1000)"]
    app.save(pid, profile)
    app.approve(pid)
    failed = app.wait_run(app.rpc("start", **args)["run_id"], ("failed",))
    assert failed["error"]["code"] == "START_TIMEOUT"
    assert closed(api_port)
    profile[0]["timeout_secs"] = 10
    app.save(pid, profile)
    once = app.rpc("review", **args)
    app.rpc("start", **args, once="wrong", expect="APPROVAL_REQUIRED")
    rid = app.rpc("start", **args, once=once["fingerprint"])["run_id"]
    eventually(lambda: not closed(api_port))
    app.rpc("stop", run_id=rid)
    assert closed(api_port)
    client.tool("start_project", **args, expect="APPROVAL_REQUIRED")
    print("PASS  occupied port, missing runtime, timeout rollback, cancel, one-time approval", flush=True)


def persistence(app, pid, client):
    import zlib
    def chunk(tag, raw):
        return struct.pack(">I", len(raw)) + tag + raw + struct.pack(">I", zlib.crc32(tag + raw))

    png = app.root / "封面.png"
    png.write_bytes(bytes.fromhex("89504E470D0A1A0A")
                    + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
                    + chunk(b"IDAT", zlib.compress(bytes([0, 10, 150, 95]))) + chunk(b"IEND", b""))
    app.rpc("cover", project_id=pid, file=str(png))
    app.rpc("edit", project_id=pid, patch=dict(note="自己的小说工具", tags=["常用"], favorite=True,
                                              accept_summary=True))
    path = Path(app.rpc("snapshot")["projects"][0]["path"])
    app.rpc("scan", roots=[str(app.root), str(path)])
    eventually(lambda: not app.rpc("snapshot")["scan"]["running"])
    assert len(app.rpc("snapshot")["projects"]) == 1
    second = node_fixture(app.root / "new")
    eventually(lambda: len(app.rpc("snapshot")["projects"]) == 2, 8)
    app.rpc("edit", project_id=pid, patch={"ignored": True})
    app.rpc("scan", roots=[])
    eventually(lambda: not app.rpc("snapshot")["scan"]["running"])
    assert not client.tool("list_projects", query="常用")["projects"]
    app.rpc("edit", project_id=pid, patch={"ignored": False})
    assert len(client.tool("list_projects", query="常用")["projects"]) == 1
    app.rpc("shutdown", stop_services=True)
    app.daemon.wait(timeout=8)
    # An MCP request launches a headless daemon from the same installed directory.
    assert client.tool("get_project", project_id=pid)["project_id"] == pid
    app.wait_started()
    project = next(p for p in app.rpc("snapshot")["projects"] if p["project_id"] == pid)
    assert project["note"] == "自己的小说工具" and project["favorite"] and project["ai_summary"] == "AI 建议的用途"
    assert Path(project["cover"]).is_file() and project["manual_profiles"]
    app.rpc("remove_root", path=str(path))
    eventually(lambda: not app.rpc("snapshot")["scan"]["running"])
    args = app.approve(pid)
    moved = path.rename(app.root / "重命名 书架")
    app.rpc("scan", roots=[])
    eventually(lambda: len(app.rpc("snapshot")["projects"]) == 3)
    client.tool("get_project", project_id=pid, expect="OUTSIDE_ROOT")
    relocated = app.rpc("relocate", project_id=pid, path=str(moved))
    assert relocated["project_id"] == pid and relocated["note"] == project["note"]
    assert relocated["cover"] == project["cover"] and relocated["profiles"] == project["profiles"]
    assert len(app.rpc("snapshot")["projects"]) == 2
    assert not app.rpc("review", **args)["approved"]
    client.tool("start_project", **args, expect="APPROVAL_REQUIRED")
    assert (moved / "starts.txt").read_text().count("started") == 1
    other = next(p for p in app.rpc("snapshot")["projects"] if p["project_id"] != pid)
    app.rpc("edit", project_id=other["project_id"], patch={"note":"保留本条"})
    app.rpc("relocate", project_id=pid, path=str(second), expect="INVALID_INPUT")
    assert any(p["note"] == "保留本条" for p in app.rpc("snapshot")["projects"])
    recent = app.rpc("snapshot")["audit"]
    assert any(a["source"] == "桌面" and a["action"] == "重新定位" and a["result"] == "INVALID_INPUT" for a in recent)
    assert app.secret not in json.dumps(recent)
    print("PASS  relocation after watch discovery, original ID and edits kept, approval reset, conflicting data retained", flush=True)
    app.rpc("cover", project_id=pid, file=None)
    assert not Path(project["cover"]).exists() and png.exists()
    assert (second / "package.json").exists()
    print("PASS  watch/rescan, ignore/restore, SQLite restart, headless MCP bootstrap, cover & manual edit retention", flush=True)


def standalone_project(app):
    app.start()
    path = node_fixture(app.root / "单独 添加")
    nested = node_fixture(path / "nested")
    item = app.rpc("add", path=str(path))
    pid = item["project_id"]
    app.rpc("edit", project_id=pid, patch={"note": "保留备注"})
    args = app.approve(pid)

    def current():
        snapshot = app.rpc("snapshot")
        assert not snapshot["roots"] and not snapshot["runs"] and not snapshot["mcp_enabled"]
        assert len(snapshot["projects"]) == 1
        project = snapshot["projects"][0]
        assert project["project_id"] == pid and project["note"] == "保留备注"
        return project

    app.rpc("scan", roots=[])
    eventually(lambda: not app.rpc("snapshot")["scan"]["running"])
    assert current()["standalone"] and app.rpc("snapshot")["scan"]["found"] == 1
    manifest = path / "package.json"
    manifest.write_text(json.dumps({"description": "新说明", "scripts": {"start": "node server.js"}}))
    eventually(lambda: current()["description"] == "新说明")
    assert current()["profiles"][0]["name"] == "start"
    app.rpc("review", **args, expect="PROFILE_MISSING")
    assert not any((p / "starts.txt").exists() for p in (path, nested))
    app.rpc("shutdown", stop_services=True)
    app.daemon.wait(timeout=8)
    moved = path.rename(app.root / "已移动")
    app.start()
    eventually(lambda: current()["missing"])
    app.rpc("relocate", project_id=pid, path=str(moved))
    assert not current()["missing"] and current()["path"] == str(moved)
    (moved / "package.json").unlink()
    app.rpc("scan", roots=[])
    eventually(lambda: not current()["profiles"])
    print("PASS  single-folder watch, rescan and offline rename without expanding roots or running code", flush=True)


def run():
    if not shutil.which("node") or not shutil.which("npm"):
        raise SystemExit("End-to-end fixtures require node and npm")
    with tempfile.TemporaryDirectory(prefix="peek-direct-") as tmp:
        app = TestApp(Path(tmp).resolve())
        try:
            standalone_project(app)
        finally:
            app.close()
    with tempfile.TemporaryDirectory(prefix="peek-check-") as tmp:
        app = TestApp(Path(tmp).resolve())
        try:
            app.start()
            pid, client = single_service(app)
            two_services(app, pid, client)
            persistence(app, pid, client)
        finally:
            app.close()


if __name__ == "__main__":
    run()
