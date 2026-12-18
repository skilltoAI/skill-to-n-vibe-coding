"""Run with python smoke.py PATH_TO_SNV_MCP."""
import json
import subprocess
import sys

with subprocess.Popen([sys.argv[1], "--stdio", "--fake"], stdin=subprocess.PIPE,
                      stdout=subprocess.PIPE, text=True, encoding="utf8") as p:
    def call(method, params, seq=None):
        msg = dict(jsonrpc="2.0", method=method, params=params)
        if seq is not None:
            msg["id"] = seq
        print(json.dumps(msg), file=p.stdin, flush=True)
        if seq is not None:
            reply = json.loads(p.stdout.readline())
            assert reply["id"] == seq and "result" in reply, reply
            return reply["result"]
    call("initialize", dict(protocolVersion="2025-06-18", capabilities={},
                            clientInfo=dict(name="smoke", version="1")), 1)
    call("notifications/initialized", {})
    tools = call("tools/list", {}, 2)["tools"]
    assert len(tools) == 36
    for i, tool in enumerate(tools, 3):
        schema = tool["inputSchema"]
        args = {}
        for k in schema["required"]:
            prop = schema["properties"][k]
            args[k] = prop.get("enum", [{"string":"123456789","array":["Enter"],"integer":1}[prop["type"]]])[0]
        r = call("tools/call", dict(name=tool["name"], arguments=args), i)
        assert r["structuredContent"]["data"]["fake"], r
    r = call("tools/call", dict(name="snv_open", arguments={"password":"invalid"}), 40)
    assert r["isError"]
    p.stdin.close()
    assert p.wait(timeout=10) == 0
    print("36 simulated calls OK, invalid input rejected")
