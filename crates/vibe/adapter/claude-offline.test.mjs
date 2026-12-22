import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {spawnSync} from "node:child_process";

// Replace both external boundaries before evaluating the actual event loop.
const adapter=readFileSync(new URL("claude.mjs",import.meta.url),"utf8")
   .replace('let pinned=false;', 'let pinned=process.env.PIN==="1";')
  .replace(/const sdk=import[\s\S]*?await import\(sdk\)\);/,
    'query=()=>({close(){},async initializationResult(){return {account:{apiProvider:"firstParty",subscriptionType:"test"},agents:[],commands:[]}},async *[Symbol.asyncIterator](){yield* JSON.parse(process.env.CASE)}});')
  .replace("candidates.find(p=>existsSync(p))","'mock'");
assert(!adapter.includes('await import(sdk)'));
test("Claude SDK receives the selected effort only as an option",()=>{
 const fake=adapter.replace("query=()=>({","query=({options})=>({effort:console.log(JSON.stringify({effort:options.effort})),");
 for(const effort of [undefined,"high","xhigh","invalid"]){
   const p=spawnSync(process.execPath,["--input-type=module","-e",fake],{
     input:JSON.stringify({op:"create",model:"mock",prompt:"test",reasoningEffort:effort})+"\n",
     env:{CASE:"[]"},encoding:"utf8"});
   const first=JSON.parse(p.stdout.trim().split("\n")[0]);
   if(effort==="invalid")assert.equal(first.type,"failed");
   else assert.equal(first.effort,effort);
 }
});
const sid="aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
const init={type:"system",subtype:"init",session_id:sid,tools:[],plugins:[],mcp_servers:[]};
const info={type:"system",subtype:"ui_invalidate",session_id:sid};
const result={type:"result",session_id:sid,subtype:"success",result:"OK"};
function run(events,resume,pinned=false){
 const proc=spawnSync(process.execPath,["--input-type=module","-e",adapter],{
   input:JSON.stringify({op:"create",model:"mock",persist:true,prompt:"test",resume})+"\n",
   env:{PIN:pinned?'1':'0',CASE:JSON.stringify(events)},encoding:"utf8"});
 assert.equal(proc.stderr,"");
 return proc.stdout.trim().split("\n").map(line=>JSON.parse(line));
}
test("UI invalidation before init for create and resume",()=>{
 for(const resume of [undefined,sid])
   assert.deepEqual(run([info,init,result],resume).map(e=>e.type),["started","text","completed"]);
});
test("fail closed on missing init, hostile fields, plugins, tools, MCP or changed session",()=>{
 for(const events of [[info],[result],[{...info,content:"hidden"},init,result],
   [info,{...init,plugins:["active"]}],[{...init,tools:["x"]}],[{...init,mcp_servers:["x"]}],
   [{...init,plugins:undefined}],[init,{...result,session_id:"other"}]]){
   const replies=run(events,sid);
   assert.equal(replies.at(-1).type,"blocked");
   assert(!replies.some(e=>e.type==="text"));
 }
});


test("discard opaque invalidate events before init without authorizing content",()=>{
 const notice={...info,event:{content:"discard"},uuid:sid,written_at:1};
 for(const resume of [undefined,sid]){
  const r=run([notice,init,result],resume);
  assert.deepEqual(r.map(x=>x.type),["started","text","completed"]);
  assert(!JSON.stringify(r).includes("discard"));
 }
 for(const seq of [[notice,result],[notice],[{...notice,tools:[]},init,result],
   [notice,{...init,plugins:["active"]}],[notice,{...init,mcp_servers:["x"]}],
   [notice,{...init,tools:["x"]}],[{...notice,subtype:"status"},init,result]]){
   const r=run(seq);
   assert.equal(r.at(-1).type,"blocked");
   assert(!r.some(x=>x.type==="text"));
 }
});
const safety={name:"cc-plugin-sec-default",path:"builtin",source:"cc-plugin-sec-default@builtin"};
const privacy={name:"cc-plugin-privacy",path:"builtin",source:"cc-plugin-privacy@builtin"};
const mac={...init,plugins:[safety,privacy],claude_code_version:"2.1.346",served_by_anthropic:true,
 apiKeySource:"none",permissionMode:"dontAsk",agents:[],skills:[],slash_commands:[],additional_directories:[]};
test("only the attested runtime with exactly its builtin safety component can return text",()=>{
 for(const resume of [undefined,sid])
   assert.deepEqual(run([mac,result],resume,true).map(x=>x.type),["started","text","completed"]);
 assert.equal(run([mac,result]).at(-1).type,"blocked");
 for(const change of [{plugins:[]},{plugins:[safety]},{plugins:[privacy]},{plugins:[safety,safety]},{plugins:[safety,privacy,safety]},...[{path:"/tmp/builtin"},{source:"other"},{source:undefined},{name:"other"},{version:"fake"}].map(p=>({plugins:[{...safety,...p},privacy]})),
   {skills:["a"]},{agents:["a"]},{tools:["x"]},{mcp_servers:[{}]},{hooks:["x"]},{plugin_errors:[{}]},
   {claude_code_version:"other"},{apiKeySource:"user"},{served_by_anthropic:false}]){
   assert.equal(run([{...mac,...change},result],sid,true).at(-1).type,"blocked");
 }
});
test("late hooks, tool events and MCP suppress all buffered text",()=>{
 const delta={type:"stream_event",event:{type:"content_block_delta",delta:{type:"text_delta",text:"hidden"}}};
 for(const event of [{type:"system",subtype:"hook_started"},{type:"mcp_status"},
   {type:"stream_event",event:{type:"content_block_start",content_block:{type:"server_tool_use"}}},
   {type:"assistant",message:{content:[{type:"tool_use"}]}}]){
   assert.deepEqual(run([mac,delta,event,result],sid,true).map(x=>x.type),["started","blocked"]);
 }
});

test("Agent tools require native result evidence, never raw payloads",()=>{
 const agent=adapter.replace("query=()=>({",`query=()=>({
  async supportedCommands(){return [{name:"demo:paint"},{name:"help",builtin:true}]},
  async mcpServerStatus(){return [{name:"demo",status:"connected",tools:[{name:"color"}]},{name:"off",status:"disabled",tools:[{name:"disabled"}]}]},`);
 function invoke(args,events){
   const p=spawnSync(process.execPath,["--input-type=module","-e",agent],{
      input:JSON.stringify({agent:true,op:"create",prompt:"Test",model:"mock",...args})+"\n",
      env:{CASE:JSON.stringify(events)},encoding:"utf8"});
   assert.equal(p.stderr,"");
   assert.ok(!p.stdout.includes("SENSITIVE"));
   return p.stdout.trim().split("\n").map(JSON.parse);
 }
 const [catalog]=invoke({op:"inventory"},[]);
 assert.deepEqual(catalog.skills.map(x=>x.name),["demo:paint"]);
 assert.deepEqual(catalog.tools.map(x=>x.name),["demo:color"]);
 const args={toolName:"demo:color"};
 assert.equal(invoke(args,[init,result]).at(-1).code,"TOOL_NOT_CALLED");
 assert.equal(invoke({skillName:"help"},[])[0].code,"SKILL_UNAVAILABLE");
 const use={type:"assistant",message:{content:[{type:"tool_use",id:"use1",name:"mcp__demo__color",input:"SENSITIVE"}]}};
 const reply={type:"user",message:{content:[{type:"tool_result",tool_use_id:"use1",content:"SENSITIVE"}]}};
 assert.deepEqual(invoke(args,[init,use,reply,result]).map(x=>x.stage||x.type),["started","tool.started","tool.completed","text","completed"]);
});
