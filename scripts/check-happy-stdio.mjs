// Windows integration regression. Requires the running desktop and its installed MCP.
// Use only an invalid ticket. No follow-up line may unblock a pending RPC.
import {spawn} from "node:child_process";
import {createInterface} from "node:readline";
import {join} from "node:path";
import assert from "node:assert/strict";
assert.equal(process.platform, "win32");
const env = {...process.env, SNV_HAPPY_SESSION:"0".repeat(64)};
delete env.SNV_BINDING;
delete env.SNV_LAB_ID;
const exe = join(env.LOCALAPPDATA, "skillto-n-vibe", "snv-mcp.exe");
const child = spawn(exe, ["--stdio", "--profile", "happy"], {windowsHide:true, env});
const lines = createInterface({input:child.stdout})[Symbol.asyncIterator]();
const send = (method, id, params={}) =>
  child.stdin.write(JSON.stringify({jsonrpc:"2.0",method,id,params})+"\n");
async function rpc(method,id,params) {
  const start = performance.now();
  send(method,id,params);
  let timer;
  try {
    const line = await Promise.race([lines.next(), new Promise((_,reject)=>{
      timer=setTimeout(()=>reject(Error("RPC blocked on stdin")),2000);
    })]);
    const answer=JSON.parse(line.value);
    assert.equal(answer.id,id);
    console.log(method, Math.round(performance.now()-start), "ms");
    return answer.result;
  } finally {clearTimeout(timer)}
}
try {
  await rpc("initialize",1,{protocolVersion:"2025-06-18",capabilities:{},clientInfo:{name:"offline",version:"1"}});
  send("notifications/initialized");
  for(let i=2;i<=5;i++) {
    const r=await rpc("tools/call",i,{name:"snv_vibe_presence",arguments:{}});
    assert.equal(r.structuredContent.ok,false);
    assert.equal(r.structuredContent.data,undefined);
  }
} finally {child.kill()}
