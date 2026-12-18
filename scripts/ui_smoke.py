"""Exercise native GPUI windows in an isolated home. Requires --features ui-driver."""
from pathlib import Path
import json
import os
import queue
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
BIN = Path(os.environ.get("PEEK_TEST_BIN", ROOT / "target" / "debug")).resolve()
EXE = BIN / ("project-peek-desktop.exe" if os.name == "nt" else "project-peek-desktop")
OUTPUT = ROOT / "target" / "ui-check"
OUTPUT.mkdir(parents=True, exist_ok=True)


class Driver:
    def __init__(self, home, demo=True):
        self.env = dict(os.environ, PROJECT_PEEK_HOME=str(home), GPUI_KIT_DRIVER="stdin",
                        GPUI_KIT_DRIVER_SIZE="1210x802")
        self.args = [str(EXE)] + (["--demo"] if demo else [])
        self.process = subprocess.Popen(self.args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        env=self.env, cwd=OUTPUT, text=True, encoding="utf-8")
        self.lines = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.process.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def send(self, command):
        print(command, file=self.process.stdin, flush=True)
        line = self.lines.get(timeout=15)
        if not line:
            raise RuntimeError(f"GPUI exited during {command!r}")
        response = json.loads(line)
        if not response["ok"]:
            raise RuntimeError(f"{command!r}: {response}")
        return response

    def windows(self, expected):
        for _ in range(50):
            items = self.send("windows")["windows"]
            if len(items) == expected:
                return items
            time.sleep(0.08)
        raise AssertionError(f"Expected {expected} window(s), got {items}")

    def shot(self, name):
        if sys.platform == "darwin":
            self.send(f"screenshot {name}.png")

    def close(self):
        if self.process.poll() is None:
            try:
                self.send("quit")
                assert self.process.wait(timeout=6) == 0
            finally:
                if self.process.poll() is None:
                    self.process.kill()
                    self.process.wait()


def smoke(home):
    ui = Driver(home)
    try:
        ui.windows(1)
        ui.send("frame 3")
        ui.shot("cards")
        ui.send("key secondary-k")
        ui.send("type 小说")
        ui.send("frame 2")
        assert ui.send("find role:textinput")["elements"][0]["value"] == "小说"
        ui.send("click label:列表视图")
        ui.send("frame 2")
        ui.shot("list")
        ui.send("click 320 164")
        ui.send("frame 2")
        ui.send("scroll 911 317 0 320")
        ui.send("frame 2")
        ui.shot("logs")
        ui.send("click label:关闭")
        ui.send("scroll 490 316 0 -812")
        ui.send("resize 880 580")
        ui.send("frame 2")
        ui.shot("narrow")
        for _ in range(10):
            ui.send("key secondary-w")
            ui.windows(0)
            subprocess.run(ui.args, timeout=5, check=True, env=ui.env, stdin=subprocess.DEVNULL)
            ui.windows(1)
            ui.send("frame 2")
            assert ui.send("find role:textinput")["elements"][0]["value"] == "小说"
        print("PASS  中文搜索、列表、日志滚动、缩放、关闭后由第二实例唤起 10 次")
    finally:
        ui.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="peek-ui-") as temp:
        smoke(Path(temp).resolve() / "data")
