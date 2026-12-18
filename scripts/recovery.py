"""Exercise recovery using only processes launched for a temporary test project."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import sqlite3
import tempfile
import threading
from urllib.parse import urlsplit

from e2e import TestApp, eventually, closed, get, service


def reused_identity(app, client, args, web):
    """An unrelated server takes the original port and has the recorded PID.

    Change only the stopped test daemon's temporary record to model OS PID
    reuse deterministically. The original process creation time stays intact.
    """
    (web / "finish").unlink(missing_ok=True)
    rid = client.tool("start_project", **args)["run_id"]
    address = app.wait_run(rid)["url"]
    port = urlsplit(address).port
    app.daemon.kill()
    app.daemon.wait(timeout=5)
    (web / "finish").touch()
    eventually(lambda: closed(port))
    requests = []

    class Other(BaseHTTPRequestHandler):
        def do_GET(self):
            requests.append(self.path)
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"other application")

        def log_message(self, *_):
            pass

    with ThreadingHTTPServer(("127.0.0.1", port), Other) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            db = sqlite3.connect(app.home / "peek.sqlite3")
            try:
                row, = db.execute("SELECT payload FROM listeners WHERE run_id=?", (rid,)).fetchone()
                record = json.loads(row)
                assert record["socket"]["port"] == port and record["socket"]["born"] > 0
                record["socket"]["pid"] = os.getpid()
                db.execute("UPDATE listeners SET payload=? WHERE run_id=?", (json.dumps(record), rid))
                db.commit()
            finally:
                db.close()
            app.start()
            status = client.tool("get_status", project_id=args["project_id"], run_id=rid)
            assert status["state"] == "failed" and not status.get("url"), status
            assert not any(s.get("url") for s in status["services"])
            app.rpc("visit", run_id=rid, expect="INVALID_INPUT")
            assert not requests, requests
            assert get(address) == b"other application"
        finally:
            server.shutdown()
            thread.join(timeout=4)
    print("PASS  matching PID and port with a different birth time rejected before HTTP probing")


def run(app):
    app.start()
    app.rpc("enable_mcp", enabled=True)
    client = app.client("recovery", app.grant("recovery", register=True, control=True))
    project = app.root / "灯塔 进程"
    web = project / "web"
    web.mkdir(parents=True)
    (web / "server.js").write_text("""
const fs = require("node:fs");
require("node:http").createServer((req,res)=>res.end("same instance")).listen(0, "127.0.0.1");
setInterval(()=>{if(fs.existsSync("finish")) process.exit(0)}, 75);
// The fixture always retires on its own if the test is interrupted.
setTimeout(()=>process.exit(0), 45000);
""")
    try:
        pid = client.tool("register_project", path=str(project))["project_id"]
        app.save(pid, [service("web", args=["server.js"])])
        args = app.approve(pid)
        run = client.tool("start_project", **args)
        rid = run["run_id"]
        address = app.wait_run(rid)["url"]
        assert get(address) == b"same instance"
        # Only terminate this test's daemon. Never signal the detached service.
        app.daemon.kill()
        app.daemon.wait(timeout=5)
        app.start()
        recovered = client.tool("get_status", project_id=pid, run_id=rid)
        if os.name == "nt":
            # Job Objects kill this daemon's process tree on handle close.
            eventually(lambda: closed(urlsplit(address).port))
            assert recovered["state"] == "failed" and not recovered.get("url"), recovered
        else:
            assert recovered["state"] == "external" and recovered["url"] == address, recovered
            assert app.rpc("visit", run_id=rid) == address
            client.tool("stop_project", run_id=rid, expect="PERMISSION_DENIED")
            assert get(address) == b"same instance"
            (web / "finish").touch()
            eventually(lambda: closed(urlsplit(address).port))
            eventually(lambda: client.tool("get_status", project_id=pid)["state"] == "stopped")
        print("PASS  crash recovery preserves ownership boundaries and releases the test listener")
        reused_identity(app, client, args, web)
    finally:
        (web / "finish").touch()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="peek-recover-") as tmp:
        instance = TestApp(Path(tmp).resolve())
        try:
            run(instance)
        finally:
            instance.close()
