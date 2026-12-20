// Node 22+, @anthropic-ai/claude-agent-sdk. No session listing, history or credentials on stdout.
import {query} from "@anthropic-ai/claude-agent-sdk";
import {homedir} from "node:os";
import {join} from "node:path";
import {createInterface} from "node:readline";
import {existsSync} from "node:fs";

const emit = event => process.stdout.write(JSON.stringify(event)+"\n");
const candidates = process.platform === "win32"
  ? [join(homedir(),".local/bin/claude.exe")]
  : [join(homedir(),".local/bin/claude"),"/opt/homebrew/bin/claude","/usr/local/bin/claude"];
const pathToClaudeCodeExecutable = candidates.find(p=>existsSync(p));
async function main(input) {
  if(!pathToClaudeCodeExecutable)throw Error();
  const env=Object.fromEntries(["PATH","HOME","USER","LOGNAME","LANG","TMPDIR","SHELL","USERPROFILE","SystemRoot","TEMP","TMP","LOCALAPPDATA","APPDATA"].filter(k=>process.env[k]).map(k=>[k,process.env[k]]));
  Object.assign(env,{CLAUDE_CODE_MAX_RETRIES:"0",CLAUDE_CODE_RETRY_WATCHDOG:"0",CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC:"1",CLAUDE_CODE_DISABLE_AUTO_MEMORY:"1",DISABLE_AUTOUPDATER:"1"});
  const options={pathToClaudeCodeExecutable,env,cwd:process.cwd(),tools:[],plugins:[],settingSources:[],strictMcpConfig:true,mcpServers:{},extraArgs:{"safe-mode":null,"no-chrome":null},permissionMode:"dontAsk",canUseTool:async()=>({behavior:"deny",message:"Disabled"}),maxTurns:1,persistSession:false,includePartialMessages:true};
  const request=input.op==="create";
  if(request && input.persist===true){
    options.persistSession=true;
    if(input.resume){
      if(!/^[a-f0-9-]{36}$/i.test(input.resume))throw Error();
      options.resume=input.resume;
    }
  }
  if(request) {if(!/^[\w.:-]{1,100}$/.test(input.model))throw Error();options.model=input.model;}
  let done;
  const gate=new Promise(resolve=>done=resolve);
  async function* messages(){
    const msg=await gate;
    if(msg)yield {type:"user",message:{role:"user",content:msg},parent_tool_use_id:null};
  }
  const agent=query({prompt:messages(),options});
  try {
    if(!request){
      const models=(await agent.supportedModels()).filter(m=>/^[\w.:-]{1,100}$/.test(m.value)).map(m=>({id:m.value,name:m.displayName,mode:"agent",capabilities:["text"],available:true,evidence:"supportedModels"}));
      emit({type:"models",models});
      return;
    }
    done(input.prompt);
    let streamed=false,session;
    const block=code=>{emit({type:"blocked",code});process.exitCode=1};
    for await(const m of agent){
      if(m.type==="system" && m.subtype==="init"){
        if(m.plugins?.length)return block("CLAUDE_PLUGINS_ACTIVE");
        if(m.tools?.length)return block("CLAUDE_TOOLS_ACTIVE");
        if(m.mcp_servers?.length)return block("CLAUDE_MCP_ACTIVE");
        if(session || ![m.plugins,m.tools,m.mcp_servers].every(Array.isArray) ||
           !m.session_id || (options.resume && m.session_id!==options.resume))
          return block("CLAUDE_ISOLATION_UNVERIFIED");
        session=m.session_id;
        emit({type:"started",id:session});
        continue;
      }
      if(!session || (m.session_id && m.session_id!==session))return block("CLAUDE_ISOLATION_UNVERIFIED");
      if(m.type==="assistant" && m.message?.content?.some(c=>c.type==="tool_use"))return block("CLAUDE_TOOLS_ACTIVE");
      if(m.type==="stream_event" && m.event.type==="content_block_delta" && m.event.delta.type==="text_delta"){
        emit({type:"text",text:m.event.delta.text});streamed=true;
      }
      if(m.type==="result"){
        if(m.subtype!=="success"||m.is_error)throw Error();
        if(!streamed && m.result)emit({type:"text",text:m.result});
        emit({type:"completed"});return;
      }
    }
    throw Error();
  }finally{done(null);agent.close()}
}
try {
  const lines=createInterface({input:process.stdin,terminal:false});
  const {value}=await lines[Symbol.asyncIterator]().next();
  lines.close();
  await main(JSON.parse(value));
}catch{emit({type:"failed"});process.exitCode=1}
