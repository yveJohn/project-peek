"""Use installed clients with fresh profiles; no model turns or global configuration."""
import json
import os
from pathlib import Path
from queue import Queue
import shutil
import subprocess
import tempfile
import threading
from urllib.parse import urlsplit

from e2e import ADAPTER, TestApp, TOOLS, closed, eventually, get, node_fixture


def clean_environment(path, home):
    env = {k: v for k, v in os.environ.items() if k.upper() in {
        "PATH", "TMPDIR", "TEMP", "TMP", "SYSTEMROOT", "COMSPEC", "LANG", "LC_ALL",
        "PATHEXT", "PROGRAMFILES", "WINDIR", "HOMEDRIVE", "USERNAME"
    }}
    env.update(HOME=str(path), USERPROFILE=str(path),
               PROJECT_PEEK_HOME=str(home),
               CODEX_HOME=str(path / "codex"), CLAUDE_CONFIG_DIR=str(path / "claude"),
               XDG_CONFIG_HOME=str(path / "config"), XDG_CACHE_HOME=str(path / "cache"),
               XDG_DATA_HOME=str(path / "data"), XDG_STATE_HOME=str(path / "state"),
               CODEX_ANALYTICS_DISABLED="1", DISABLE_TELEMETRY="1", DISABLE_AUTOUPDATER="1",
               CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1", CLAUDE_CODE_DISABLE_CLAUDE_MDS="1",
               OPENAI_BASE_URL="http://127.0.0.1:9/v1", ANTHROPIC_BASE_URL="http://127.0.0.1:9",
               HTTP_PROXY="http://127.0.0.1:9", HTTPS_PROXY="http://127.0.0.1:9",
               NO_PROXY="127.0.0.1,localhost", NO_COLOR="1")
    return env


class Codex:
    def __init__(self, cli, cwd, env):
        self.seq = 0
        self.out = Queue()
        self.thread = None
        self.proc = subprocess.Popen([cli, "app-server"], cwd=cwd, env=env, text=True, encoding="utf-8",
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.proc.stdout:
            self.out.put(json.loads(line))
        self.out.put(None)

    def send(self, method, params, wait=True):
        self.seq += 1
        msg = {"jsonrpc": "2.0", "method": method, "params": params}
        if wait:
            msg["id"] = self.seq
        print(json.dumps(msg), file=self.proc.stdin, flush=True)
        while wait:
            reply = self.out.get(timeout=25)
            assert reply is not None, f"Codex exited during {method}"
            if reply.get("id") == self.seq:
                assert "result" in reply, (method, reply.get("error"))
                return reply["result"]

    def connect(self, cwd):
        self.send("initialize", {"clientInfo":{"name":"project-peek-local-check","version":"1.0.0"},
                                 "capabilities":{"experimentalApi":True}})
        self.send("initialized", {}, False)
        session = self.send("thread/start", {"cwd":str(cwd), "ephemeral":True, "approvalPolicy":"never",
                                             "sandbox":"read-only"})
        self.thread = session["thread"]["id"]
        status = self.send("mcpServerStatus/list", {"serverName":"project-peek", "threadId":self.thread})
        assert set(status["data"][0]["tools"]) == TOOLS

    def tool(self, name, **params):
        response = self.send("mcpServer/tool/call", {"threadId":self.thread, "server":"project-peek",
                                                     "tool":name, "arguments":params})
        return response.get("structuredContent") or json.loads(response["content"][0]["text"])

    def close(self):
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=6)
        except subprocess.TimeoutExpired:
            self.proc.terminate()
            self.proc.wait(timeout=8)


def run(app, base):
    app.start()
    app.rpc("enable_mcp", enabled=True)
    workspace = base / "clients"
    workspace.mkdir()
    env = clean_environment(workspace, app.home)
    env_path = {"PROJECT_PEEK_HOME": str(app.home)}
    codex = shutil.which("codex")
    claude = shutil.which("claude")
    assert codex and claude, "Requires installed Codex and Claude Code CLIs"
    appdir = Path(env["CODEX_HOME"])
    appdir.mkdir()
    Path(env["CLAUDE_CONFIG_DIR"]).mkdir()
    who = app.grant("Codex", register=True, control=True)
    other = app.grant("Claude Code", control=True)
    argv = ["--grant", who]
    # The production snippets don't need a test home override.
    q = lambda v: json.dumps(v, ensure_ascii=False)
    config = (f'[mcp_servers.project-peek]\ncommand = {q(str(ADAPTER))}\nargs = {q(argv)}\n'
              f'env = {{ PROJECT_PEEK_HOME = {q(str(app.home))} }}\n')
    (appdir / "config.toml").write_text(config, encoding="utf-8")

    def invoke(*args):
        result = subprocess.run(list(args), check=True, capture_output=True, timeout=35, cwd=workspace,
                                env=env, text=True, encoding="utf-8")
        return result.stdout

    print(invoke(codex, "--version").strip(), invoke(claude, "--version").strip(), flush=True)
    parsed = json.loads(invoke(codex, "mcp", "get", "project-peek", "--json"))
    assert parsed["transport"]["command"] == str(ADAPTER)
    assert parsed["transport"]["args"] == argv
    entry = dict(type="stdio", command=str(ADAPTER), args=["--grant", other], env=env_path)
    invoke(claude, "mcp", "add-json", "--scope", "user", "project-peek", q(entry))
    info = invoke(claude, "mcp", "get", "project-peek")
    assert "Connected" in info and str(ADAPTER) in info, info[:350]
    print("PASS  isolated Claude Code MCP connection and Codex config", flush=True)
    api = Codex(codex, workspace, env)
    try:
        api.connect(workspace)
        path = node_fixture(app.root / "物语 书架")
        proj = api.tool("register_project", path=str(path), summary="离线检查")
        pid = proj["project_id"]
        args = dict(project_id=pid, profile="dev")
        assert api.tool("start_project", **args)["code"] == "APPROVAL_REQUIRED"
        app.approve(pid)
        rid = api.tool("start_project", **args)["run_id"]
        ready = app.wait_run(rid)
        assert api.tool("get_status", project_id=pid)["url"] == ready["url"]
    finally:
        api.close()
    assert get(ready["url"]) == b"peek-test"
    app.rpc("stop", run_id=rid)
    eventually(lambda: closed(urlsplit(ready["url"]).port))
    print("PASS  Codex connected to seven tools, registered, waited for approval, started, read status, disconnected")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="peek-cli-") as tmp:
        folder = Path(tmp).resolve()
        instance = TestApp(folder)
        try:
            run(instance, folder)
        finally:
            instance.close()
