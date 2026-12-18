"""Concurrent start through the native UI, Codex app-server and Claude Code.

Uses two real CLI clients, without accounts or model providers. The only
Messages endpoint is a loopback fixture that emits two prescribed tool calls.
It has no access to the daemon, no terminal tools, and no project credentials.
"""
import json
import secrets
import shutil
import subprocess
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from client_check import Codex, clean_environment
from e2e import ADAPTER, TestApp, eventually, get, node_fixture
from ui_smoke import Driver

START = "mcp__project-peek__start_project"
STATUS = "mcp__project-peek__get_status"


def make_fixture(args, barrier, ready, evidence):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def output(self, data, kind="application/json"):
            self.send_response(200)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            if self.path.startswith("/v1/messages/count_tokens"):
                self.output(b'{"input_tokens":100}')
                return
            if not self.path.startswith("/v1/messages"):
                self.send_error(404)
                return
            responses = {}
            for message in body.get("messages", []):
                for item in message.get("content", []):
                    if isinstance(item, dict) and item.get("type") == "tool_result":
                        responses[item["tool_use_id"]] = json.dumps(item["content"], ensure_ascii=False)
            tools = {t["name"] for t in body.get("tools", [])}
            block = dict(type="text", text="Complete")
            reason = "end_turn"
            if "toolu_get_status" in responses:
                evidence["status"] = responses["toolu_get_status"]
            elif "toolu_start" in responses:
                evidence["start"] = responses["toolu_start"]
                if ready.wait(12):
                    block = dict(type="tool_use", id="toolu_get_status", name=STATUS,
                                 input={"project_id":args["project_id"]})
                    reason = "tool_use"
            elif START in tools and STATUS in tools:
                barrier.wait(timeout=20)
                block = dict(type="tool_use", id="toolu_start", name=START, input=args)
                reason = "tool_use"
            else:
                evidence["tools"] = [t for t in tools if t.startswith("mcp__project-peek")]
            message = dict(id="msg_" + secrets.token_hex(10), type="message", role="assistant",
                           model=body["model"], stop_reason=None, stop_sequence=None, content=[],
                           usage={"input_tokens":100,"output_tokens":1})
            if not body.get("stream"):
                self.output(json.dumps(dict(message, content=[block], stop_reason=reason)).encode())
                return
            if block["type"] == "text":
                header = dict(type="text", text="")
                delta = dict(type="text_delta", text=block["text"])
            else:
                header = dict(block, input={})
                delta = dict(type="input_json_delta", partial_json=json.dumps(block["input"]))
            events = [
                dict(type="message_start", message=message),
                dict(type="content_block_start", index=0, content_block=header),
                dict(type="content_block_delta", index=0, delta=delta),
                dict(type="content_block_stop", index=0),
                dict(type="message_delta", delta=dict(stop_reason=reason, stop_sequence=None),
                     usage={"output_tokens":24}),
                dict(type="message_stop"),
            ]
            self.output("".join("event: "+e["type"]+"\ndata: "+json.dumps(e)+"\n\n" for e in events).encode(),
                        "text/event-stream")
    return Handler


def race(app):
    app.start()
    app.rpc("enable_mcp", enabled=True)
    fixture = node_fixture(app.root / "Moonbook")
    project = app.rpc("add", path=str(fixture))
    pid = project["project_id"]
    args = app.approve(pid)
    workspace = app.home.parent / "clients"
    workspace.mkdir()
    env = clean_environment(workspace, app.home)
    codex_home = Path(env["CODEX_HOME"])
    codex_home.mkdir()
    Path(env["CLAUDE_CONFIG_DIR"]).mkdir()
    codex_grant = app.grant("Codex", control=True)
    claude_grant = app.grant("Claude Code", control=True)
    (codex_home / "config.toml").write_text(
        '[mcp_servers.project-peek]\ncommand = ' + json.dumps(str(ADAPTER)) +
        '\nargs = ' + json.dumps(["--grant",codex_grant]) +
        '\nenv = { PROJECT_PEEK_HOME = ' + json.dumps(str(app.home)) + ' }\n', encoding="utf-8")
    config = {"mcpServers":{"project-peek":{"type":"stdio","command":str(ADAPTER),
              "args":["--grant",claude_grant],"env":{"PROJECT_PEEK_HOME":str(app.home)}}}}
    ui = Driver(app.home, demo=False)
    codex = Codex(shutil.which("codex"), workspace, env)
    ready = threading.Event()
    barrier = threading.Barrier(3, timeout=18)
    evidence = {}
    web = ThreadingHTTPServer(("127.0.0.1", 0), make_fixture(args, barrier, ready, evidence))
    threading.Thread(target=web.serve_forever, daemon=True).start()

    def launch_claude():
        server = f"http://127.0.0.1:{web.server_port}"
        proc = subprocess.run([shutil.which("claude"), "-p", "Run the local integration fixture.",
               "--strict-mcp-config", "--mcp-config", json.dumps(config),
               "--no-session-persistence", "--setting-sources", "", "--disable-slash-commands",
               "--tools", "", "--allowedTools", START + "," + STATUS, "--system-prompt", "Local test."],
               env=dict(env, ANTHROPIC_BASE_URL=server, ANTHROPIC_API_KEY=secrets.token_hex(24),
                        ENABLE_TOOL_SEARCH="false"), cwd=workspace,
               capture_output=True, timeout=40, text=True, encoding="utf-8")
        if proc.returncode or not evidence.get("start"):
            print("Claude CLI:", proc.returncode, proc.stderr[:180], proc.stdout[:180],
                  "tools:", evidence.get("tools"), flush=True)
        return proc.returncode

    def launch_codex():
        barrier.wait()
        return codex.tool("start_project", **args)
    try:
        codex.connect(workspace)
        ui.windows(1)
        eventually(lambda: ui.send("find label:启动并访问")["elements"])
        with ThreadPoolExecutor(2) as pool:
            claude = pool.submit(launch_claude)
            direct = pool.submit(launch_codex)
            barrier.wait()
            ui.send("click label:启动并访问")
            rid = direct.result()["run_id"]
            active = app.wait_run(rid)
            ready.set()
            assert claude.result() == 0
        assert rid in evidence["start"] and rid in evidence["status"], evidence
        assert active["url"] in evidence["status"]
        assert codex.tool("get_status", project_id=pid)["url"] == active["url"]
        visits = app.home / "test-visits"
        eventually(lambda: visits.exists())
        assert visits.read_text().splitlines() == [active["url"]]
        assert get(active["url"]) == b"peek-test" and (fixture / "starts.txt").read_text() == "started\n"
        assert len(app.rpc("snapshot")["runs"]) == 1
        print("PASS  real desktop + Codex + Claude Code (loopback test responses), one run, one URL, one start")
    finally:
        ready.set()
        web.shutdown()
        web.server_close()
        codex.close()
        ui.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="peek-clients-") as tmp:
        instance = TestApp(Path(tmp).resolve())
        try:
            race(instance)
        finally:
            instance.close()
