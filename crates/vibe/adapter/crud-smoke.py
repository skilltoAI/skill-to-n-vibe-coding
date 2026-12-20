"""Isolated opt-in smoke test. New private CODEX_HOME, no inference or deletion."""
import argparse
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import tempfile
import time
import uuid


def start(argv, **env):
    return subprocess.Popen(argv, cwd=root, env={**clean, **env}, text=True,
                            encoding="utf-8", stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                            creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0))


def rpc(process, method, params):
    ident = uuid.uuid4().hex
    msg = {"jsonrpc": "2.0", "method": method, "params": params}
    if method not in ("initialized", "notifications/initialized"):
        msg["id"] = ident
    process.stdin.write(json.dumps(msg) + "\n")
    process.stdin.flush()
    if "id" not in msg:
        return
    while True:
        reply = json.loads(process.stdout.readline())
        if reply.get("id") == ident:
            assert "result" in reply, method
            return reply["result"]


def tool(method, error=None, **kwargs):
    data = rpc(mcp, "tools/call", {"name": "snv_vibe_" + method,
               "arguments": kwargs})["structuredContent"]
    if error:
        assert data["error"]["code"] == error, method
        return
    assert data["ok"], (method, data.get("error", {}).get("code"))
    return data["data"]


def manage(operation, error=None, **args):
    return tool("manage", error, **grant, operation=operation,
                requestId=uuid.uuid4().hex, **args)


def init_session():
    app = start([args.codex, "app-server", "--listen", "stdio://", "-c",
                 "features.apps=false", "-c", "features.plugins=false",
                 "-c", "features.hooks=false", "-c", "features.shell_tool=false"])
    try:
        rpc(app, "initialize", {"clientInfo": {"name": "snv_crud_lab", "version": "1"}})
        rpc(app, "initialized", {})
        thread = rpc(app, "thread/start", {"cwd": str(root), "sandbox": "read-only",
                     "approvalPolicy": "untrusted", "ephemeral": False})["thread"]
        assert Path(thread["cwd"]).resolve() == root and not thread.get("turns")
        rpc(app, "thread/name/set", {"threadId": thread["id"], "name": "Demo"})
        (root / "thread.txt").write_text(thread["id"], encoding="ascii")
        app.stdin.close()
        app.wait(timeout=8)
    finally:
        if app.poll() is None:
            app.terminate()


def run():
    global grant
    rpc(mcp, "initialize", {"protocolVersion": "2025-03-26", "capabilities": {},
        "clientInfo": {"name": "snv_crud_lab", "version": "1"}})
    rpc(mcp, "notifications/initialized", {})
    assert len(rpc(mcp, "tools/list", {})["tools"]) == 10
    device, = tool("catalog")["devices"]
    grant = {k: device[k] for k in ("deviceId", "grantId", "revision")}
    grant["toolId"] = "codex"
    project, = tool("projects", **grant)["items"]
    target = dict(projectId=project["projectId"])
    s, = tool("sessions", **grant, **target)["items"]
    selection = dict(**target, sessionId=s["sessionId"])
    assert manage("desktop.attachSession", **selection)["status"] == "manual_required"
    folder, = manage("project.folders")["items"]
    p = manage("project.register", folderRef=folder["folderRef"],
               expectedVersion=folder["version"], name="Local")
    update = manage("project.update", projectId=p["projectId"], name="Renamed",
                    expectedVersion=p["version"])
    manage("project.unshare", "VERSION_CONFLICT", projectId=p["projectId"],
           expectedVersion=p["version"])
    manage("project.unshare", projectId=p["projectId"], expectedVersion=update["version"])
    assert len(tool("projects", **grant)["items"]) == 1
    print("Project registration, update, stale version, unshare and manual guidance OK", flush=True)
    for op in ["session.rename", "session.archive", "session.restore"]:
        info = manage("capabilities", **selection)
        assert op in info["operations"], (op, info["operations"])
        params = {"name": "Renamed session"} if op == "session.rename" else {}
        manage(op, **selection, expectedVersion=info["version"], **params)
        rows = tool("sessions", **grant, **target)["items"]
        archived = manage("session.archived", **target)["items"]
        if op == "session.rename":
            assert rows[0]["title"] == "Renamed session"
        else:
            assert not rows and len(archived) == int(op == "session.archive")
        assert root.is_dir()
        print(op, "OK", flush=True)
    with sqlite3.connect((root / "home/state_5.sqlite").as_uri()+"?mode=ro", uri=True) as c:
        assert c.execute("select name, archived, has_user_event from threads").fetchall() == [
            ("Renamed session", 0, 0)]
    print("Original empty fixture restored and not automatically shared", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for flag in ("control", "mcp", "codex"):
        parser.add_argument("--" + flag, type=lambda p: str(Path(p).resolve(strict=True)), required=True)
    parser.add_argument("--serve", action="store_true", help="write a private Happy config and serve for up to two hours")
    args = parser.parse_args()
    if not __debug__:
        raise SystemExit("Do not use optimized Python for these assertions")
    if os.name != "nt":
        os.umask(0o077)
    root = Path(tempfile.mkdtemp(prefix="snv-crud-")).resolve()
    if os.name == "nt":
        subprocess.run(["icacls",str(root),"/inheritance:r","/grant:r",os.environ["USERNAME"]+":(OI)(CI)F"],check=True,stdout=subprocess.DEVNULL)
    (root / "home").mkdir()
    clean = {k: v for k, v in os.environ.items() if not k.upper().startswith(("CODEX", "OPENAI", "SNV_"))}
    clean["CODEX_HOME"] = str(root / "home")
    init_session()
    settings = {"SNV_LAB_ID": secrets.token_hex(16), "SNV_BINDING": secrets.token_hex(32)}
    lab = start([args.control, "--ignored", "--exact", "vibe_tests::happy_lab"],
                **settings, SNV_CODEX=args.codex, SNV_CRUD_FIXTURE=str(root))
    try:
        sock = Path("/tmp") / ("snv-crud-"+settings["SNV_LAB_ID"]) / "test.sock"
        for _ in range(120):
            if (os.path.exists("\\\\.\\pipe\\snv-lab-"+settings["SNV_LAB_ID"]) if os.name=="nt" else sock.exists()):
                break
            assert lab.poll() is None, "lab exited"
            time.sleep(.1)
        else:
            raise TimeoutError("lab startup timed out")
        if args.serve:
            profile = root / "happy.json"
            profile.write_text(json.dumps({"command":args.mcp,"args":["--stdio","--profile","happy"],"env":settings}),encoding="utf-8")
            print(profile,flush=True)
            raise SystemExit(lab.wait(timeout=7250))
        mcp = start([args.mcp, "--stdio", "--profile", "happy"], **settings)
        try:
            run()
        finally:
            mcp.terminate()
            mcp.wait(timeout=5)
    finally:
        lab.terminate()
        lab.wait(timeout=5)
