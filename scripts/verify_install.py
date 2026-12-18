"""Launch the uninstrumented product twice using disposable application data.

Staging only touches a temporary folder. The test never installs, moves or
replaces the user's copy, nor does it start the project it registers.
"""
import argparse
import os
from pathlib import Path
import plistlib
import shutil
import socket
import subprocess
import tempfile
import time

from e2e import TestApp, BIN, SUFFIX, eventually

NAMES = ["project-peek-" + name + SUFFIX for name in ("desktop", "daemon", "mcp")]


def stage(source, target):
    for name in NAMES:
        assert (source / name).is_file(), f"Missing {source / name}"
    if (source.parent / "Info.plist").is_file() and os.name != "nt":
        subprocess.run(["ditto", source.parent.parent, target.parent.parent], check=True)
        subprocess.run(["codesign", "--verify", "--deep", "--strict", target.parent.parent], check=True)
    else:
        target.mkdir(parents=True, exist_ok=True)
        for name in NAMES:
            shutil.copy2(source / name, target / name)


def wait_closed(app):
    def check():
        try:
            with app.stream() as f:
                return not f.read(2)
        except (OSError, socket.timeout):
            return True
    eventually(check, 12)


def installed_version(target):
    if os.name == "nt":
        command = ("$v = [Diagnostics.FileVersionInfo]::GetVersionInfo($env:PEEK_CHECK_EXE);"
                   "($v.FileMajorPart,$v.FileMinorPart,$v.FileBuildPart,$v.FilePrivatePart) -join '.'")
        value = subprocess.check_output(
            [Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe",
             "-NoProfile", "-NonInteractive", "-Command", command],
            env=dict(os.environ, PEEK_CHECK_EXE=str(target / NAMES[0])), text=True).strip()
    else:
        with (target.parent / "Info.plist").open("rb") as source:
            value = plistlib.load(source)["CFBundleShortVersionString"]
    version = tuple(int(n) for n in value.split("."))
    assert any(version), "Installed product has no version resource"
    return version


def check(base, previous, installed=None, clean=False, upgrade=False):
    if clean:
        available = [name for name in ("rustc", "cargo", "node", "npm") if shutil.which(name)]
        if available:
            raise SystemExit(f"Clean-host check requires a machine without {available}")
    app = TestApp(base)
    target = base / "本机 安装"
    if os.name == "nt":
        target = target / "Project Peek"
        app.env["PATH"] = os.environ["SystemRoot"] + r"\System32;" + os.environ["SystemRoot"]
    else:
        target = target / "项目一览.app" / "Contents" / "MacOS"
        app.env["PATH"] = "/usr/bin:/bin:/usr/sbin:/sbin"
    if installed:
        target = installed.resolve(strict=True)
    app.env.pop("GPUI_KIT_DRIVER", None)
    project = app.root / "示例"
    project.mkdir()
    (project / "package.json").write_text('{"scripts":{"dev":"node app.js"}}')
    adapter = target / NAMES[2]
    grant = None
    versions = []
    for attempt, source in enumerate((previous, BIN)):
        if not installed:
            stage(source, target)
        elif attempt and upgrade:
            input("Install the newer build at the same path, then press Enter to verify it. ")
        if installed:
            for name in NAMES:
                assert (target / name).is_file(), f"Missing {target / name}"
            versions.append(installed_version(target))
            if attempt and upgrade:
                assert versions[1] > versions[0], f"Expected a newer version, found {versions}"
        desktop = target / NAMES[0]
        proc = subprocess.Popen([desktop], cwd=target, env=app.env)
        try:
            app.wait_started()
            time.sleep(1)
            assert proc.poll() is None
            assert not (app.home / "desktop.log").exists(), "Native window initialization failed"
            subprocess.run([desktop], env=app.env, timeout=6, cwd=target, check=True)
            eventually(lambda: not (app.home / "activate").exists())
            assert proc.poll() is None, "A second launch replaced the active process"
            snapshot = app.rpc("snapshot")
            if clean:
                found = [name for name in ("cargo", "node", "npm") if snapshot["runtimes"].get(name)]
                assert not found, f"Daemon found runtimes on clean host: {found}"
            if grant is None:
                assert not snapshot["projects"] and not snapshot["mcp_enabled"]
                p = app.rpc("add", path=str(project))
                pid = p["project_id"]
                app.rpc("edit", project_id=pid, patch={"note":"我的备注", "favorite":True})
                app.save(pid, p["profiles"][0]["services"], name="preview")
                app.rpc("enable_mcp", enabled=True)
                grant = app.grant("upgrade-test")
            else:
                restored = snapshot["projects"][0]
                assert restored["project_id"] == pid and restored["note"] == "我的备注"
                assert restored["favorite"] and restored["profiles"][0]["name"] == "preview"
                assert snapshot["grants"][0]["grant_id"] == grant and snapshot["mcp_enabled"]
            subprocess.run([adapter, "--grant", grant, "--check"], env=app.env, cwd=app.home,
                           check=True, timeout=12, stdout=subprocess.PIPE)
            assert not app.rpc("snapshot")["runs"]
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=8)
            app.close()
            wait_closed(app)
    mode = ("restart at installed location " + str(versions) if installed else
            "same-build replacement" if previous == BIN else "replacement from " + str(previous))
    print("PASS  production desktop cold start, single instance, restricted PATH,",
          mode, "project, note, profile and MCP grant retained")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    location = parser.add_mutually_exclusive_group()
    location.add_argument("--previous-bin", type=Path, default=BIN,
                          help="copy a previous build to temporary storage before the current one")
    location.add_argument("--installed-bin", type=Path,
                          help="run from this installation without copying or modifying its binaries")
    parser.add_argument("--require-clean", action="store_true",
                        help="fail when Rust or Node.js are detected instead of masking them")
    parser.add_argument("--wait-for-upgrade", action="store_true",
                        help="pause while the tester installs a newer version at this same location")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Enable Python assertions for acceptance testing")
    if args.wait_for_upgrade and not args.installed_bin:
        parser.error("--wait-for-upgrade requires --installed-bin")
    with tempfile.TemporaryDirectory(prefix="peek-package-") as tmp:
        check(Path(tmp).resolve(), args.previous_bin.resolve(), args.installed_bin,
              args.require_clean, args.wait_for_upgrade)
