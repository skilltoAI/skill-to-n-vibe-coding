// Node 22+, @anthropic-ai/claude-agent-sdk. No session listing, history or credentials on stdout.
import {createHash} from "node:crypto";
import {fileURLToPath} from "node:url";
import {lstatSync,readFileSync,realpathSync} from "node:fs";
import {execFileSync} from "node:child_process";

function checkFile(path,digest){
  const st=lstatSync(path);
  if(!st.isFile() || st.uid!==process.getuid() || (st.mode&0o022) ||
     realpathSync(path)!==path || createHash("sha256").update(readFileSync(path)).digest("hex")!==digest)
    throw Error();
}
function pinnedRuntime(cli,sdk){
  const exe=join(homedir(),".local/share/claude/versions/2.1.346");
  const root=join(homedir(),"Library/Application Support/ai.skillto.vibe.client/vibe-claude/node_modules/@anthropic-ai/claude-agent-sdk");
  if(realpathSync(cli)!==exe || fileURLToPath(sdk)!==join(root,"sdk.mjs"))throw Error();
  if(["/Library/Application Support/ClaudeCode/managed-settings.json",
      "/Library/Application Support/ClaudeCode/managed-settings.d",
      "/Library/Managed Preferences/com.anthropic.claudecode.plist",
      join(homedir(),"Library/Managed Preferences/com.anthropic.claudecode.plist")].some(p=>existsSync(p)))
    throw Error();
  checkFile(exe,"65f4f3b6c732e4207d2aec33a56242f7d56174de531c76ac7ac5af402dc62136");
  checkFile(join(root,"sdk.mjs"),"a6db9677d0a8a90e454565944644b2b6f1ae039a765d357157bcbf2be24abb58");
  execFileSync("/usr/bin/codesign",["--verify","--strict",
    '-R=anchor apple generic and certificate leaf[subject.OU] = "Q6L2SF6YDW" and identifier "com.anthropic.claude-code"',exe],
    {stdio:"ignore",timeout:10000});
  return exe;
}
const empty=a=>Array.isArray(a)&&a.length===0;
function securityOnly(m){
  const names=["cc-plugin-sec-default","cc-plugin-privacy"];
  return m.plugins.length===names.length && names.every(name=>m.plugins.some(p=>
    p?.name===name && p.path==="builtin" && p.source===name+"@builtin" &&
    Object.keys(p).length===3)) && m.claude_code_version==="2.1.346" &&
    m.served_by_anthropic===true && m.apiKeySource==="none" && m.permissionMode==="dontAsk" &&
    [m.agents,m.skills,m.slash_commands,m.additional_directories].every(empty);
}
function forbidden(m){
  if(m.subtype?.startsWith("hook_") || ("hooks" in m && !empty(m.hooks)) ||
     ("plugin_errors" in m && !empty(m.plugin_errors)))return "CLAUDE_ISOLATION_UNVERIFIED";
  if(m.type.startsWith("mcp_") || m.mcp_servers?.length)return "CLAUDE_MCP_ACTIVE";
  if(m.tools?.length || "tool_use" in m || m.parent_tool_use_id!=null ||
     m.type.includes("tool") || m.event?.delta?.type==="input_json_delta" ||
     m.event?.delta?.stop_reason==="tool_use" || m.message?.stop_reason==="tool_use" ||
     [m.event?.content_block,...(Array.isArray(m.message?.content)?m.message.content:[])]
       .some(b=>b?.type?.includes("tool")))return "CLAUDE_TOOLS_ACTIVE";
}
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
  const block=code=>{emit({type:"blocked",code});process.exitCode=1};
  let pinned=false;
  let runtime=pathToClaudeCodeExecutable,query;
  try{
    const sdk=import.meta.resolve("@anthropic-ai/claude-agent-sdk");
    if(process.platform==="darwin" && input.op==="create" &&
       realpathSync(runtime)===join(homedir(),".local/share/claude/versions/2.1.346")){
      runtime=pinnedRuntime(runtime,sdk);
      pinned=true;
    }
    ({query}=await import(sdk));
  }catch{return block("CLAUDE_ISOLATION_UNVERIFIED")}
  const env=Object.fromEntries(["PATH","HOME","USER","LOGNAME","LANG","TMPDIR","SHELL","USERPROFILE","SystemRoot","TEMP","TMP","LOCALAPPDATA","APPDATA"].filter(k=>process.env[k]).map(k=>[k,process.env[k]]));
  Object.assign(env,{CLAUDE_CODE_MAX_RETRIES:"0",CLAUDE_CODE_RETRY_WATCHDOG:"0",CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC:"1",CLAUDE_CODE_DISABLE_AUTO_MEMORY:"1",DISABLE_AUTOUPDATER:"1"});
  const native=input.agent===true && ["create","inventory"].includes(input.op);
  const options=native?{pathToClaudeCodeExecutable:runtime,env,cwd:process.cwd(),settingSources:["user","project","local"],permissionMode:"default",canUseTool:async()=>({behavior:"deny",message:"Native permission required"}),persistSession:false,includePartialMessages:true}:{pathToClaudeCodeExecutable:runtime,env,cwd:process.cwd(),tools:[],plugins:[],settingSources:[],strictMcpConfig:true,mcpServers:{},extraArgs:{"safe-mode":null,"no-chrome":null},permissionMode:"dontAsk",canUseTool:async()=>({behavior:"deny",message:"Disabled"}),maxTurns:1,persistSession:false,includePartialMessages:true};
  const request=input.op==="create";
  if(request && !native){
    Object.assign(env,{CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS:"1",CLAUDE_CODE_DISABLE_ATTACHMENTS:"1",CLAUDE_CODE_DISABLE_BUNDLED_SKILLS:"1",CLAUDE_CODE_DISABLE_CLAUDE_MDS:"1",});
    Object.assign(options,{skills:[],verbatimPrompts:true,includeHookEvents:true});
    options.extraArgs["disable-slash-commands"]=null;
    // Session-only restrictions. Do not disable the mandatory safety component.
    if(pinned)options.settings={enabledPlugins:Object.fromEntries(["cc-plugin-agents-md","cc-plugin-plugin-authoring","cc-plugin-verbs"].map(n=>[n+"@builtin",false]))};
  }
  if(request && input.persist===true){
    options.persistSession=true;
    if(input.resume){
      if(!/^[a-f0-9-]{36}$/i.test(input.resume))throw Error();
      options.resume=input.resume;
    }
  }
  if(request) {if(!/^[\w.:-]{1,100}$/.test(input.model))throw Error();options.model=input.model;
    if(input.reasoningEffort!=null){
      if(!["low","medium","high","xhigh","max"].includes(input.reasoningEffort))throw Error();
      options.effort=input.reasoningEffort;
    }}
  let done;
  const gate=new Promise(resolve=>done=resolve);
  async function* messages(){
    const msg=await gate;
    if(msg)yield {type:"user",message:{role:"user",content:msg},parent_tool_use_id:null};
  }
  const agent=query({prompt:messages(),options});
  try {
    if(native){
      const ir=await agent.initializationResult();
      if(ir.account?.apiProvider!=="firstParty" || !ir.account.subscriptionType ||
         ir.account.apiKeySource!=null || ir.account.tokenSource!=null)
        return block("CLAUDE_ISOLATION_UNVERIFIED");
      const valid=n=>typeof n==="string" && /^[a-zA-Z0-9][\w.-]{0,99}(:[a-zA-Z0-9][\w.-]{0,99})?$/.test(n);
      const tools=[],mcpServers=[],skills=[],plugins=new Set(),mapping=new Map();
      if(input.op==="inventory" || input.skillName){
        const commands=await agent.supportedCommands();
        for(const {name,builtin} of commands){
          if(builtin || !valid(name) || commands.filter(c=>c.name===name).length!==1)continue;
          const pluginId=name.includes(":")?name.split(":")[0]:undefined;
          if(pluginId)plugins.add(pluginId);
          skills.push({name,enabled:true,pluginId});
        }
      }
      if(input.op==="inventory" || input.toolName){
        let statuses=await agent.mcpServerStatus();
        // Initialization may resolve before the native MCP handshake finishes.
        // Only wait when listing capabilities or resolving an explicit target.
        for(let i=0;i<12 && statuses.some(s=>s.status==="pending" &&
            (!input.toolName || input.toolName.startsWith(s.name+":")));i++){
          await new Promise(resolve=>setTimeout(resolve,250));
          statuses=await agent.mcpServerStatus();
        }
        for(const m of statuses){
          if(m.status!=="connected" || !valid(m.name) || m.name.includes(":"))continue;
          mcpServers.push({name:m.name,enabled:true});
          for(const t of m.tools??[]){
            const name=m.name+":"+t.name;
            if(!valid(name))continue;
            tools.push({name,enabled:true});
            mapping.set("mcp__"+m.name+"__"+t.name,name);
          }
        }
      }
      if(!request){
        emit({type:"inventory",autoSelect:true,skills:skills.slice(0,256),plugins:[...plugins].map(name=>({name,enabled:true})),tools:tools.slice(0,256),mcpServers});
        return;
      }
      if(input.skillName && !skills.some(t=>t.name===input.skillName))return block("SKILL_UNAVAILABLE");
      if(input.toolName && !tools.some(t=>t.name===input.toolName))return block("TOOL_UNAVAILABLE");
      const prefix=input.skillName?"/"+input.skillName+" ":input.toolName?"Use tool "+input.toolName+" for the following request.\n":"";
      done(prefix+input.prompt);
      let session,called=false,streamed=false;const calls=new Map();
      const progress=(stage,toolCallId,name)=>emit({type:"progress",stage,toolCallId,name});
      for await(const m of agent){
        if(m.type==="system" && m.subtype==="init"){
          if(session || !m.session_id || (options.resume && m.session_id!==options.resume))return block("CLAUDE_ISOLATION_UNVERIFIED");
          session=m.session_id;
          emit({type:"started",id:session});
          if(input.skillName)progress("skill.selected",session,input.skillName);
          continue;
        }
        if(!session && m.type==="system")continue;
        if(!session || m.session_id && m.session_id!==session)return block("CLAUDE_ISOLATION_UNVERIFIED");
        if(m.type==="assistant"||m.type==="user"){
          for(const c of Array.isArray(m.message?.content)?m.message.content:[]){
            if(c.type==="tool_use" && valid(c.id)){
              const name=mapping.get(c.name)??c.name;
              if(!valid(name))continue;
              calls.set(c.id,name);
              progress("tool.started",c.id,name);
            }
            if(c.type==="tool_result" && calls.has(c.tool_use_id)){
              const name=calls.get(c.tool_use_id);
              calls.delete(c.tool_use_id);
              if(!c.is_error && name===input.toolName)called=true;
              progress(c.is_error?"tool.failed":"tool.completed",c.tool_use_id,name);
            }
          }
        }
        if(m.type==="stream_event" && m.event?.delta?.type==="text_delta"){
          emit({type:"text",text:m.event.delta.text});streamed=true;
        }
        if(m.type==="result"){
          if(m.subtype!=="success"||m.is_error)throw Error();
          if(input.toolName&&!called)return block("TOOL_NOT_CALLED");
          if(!streamed&&m.result)emit({type:"text",text:m.result});
          emit({type:"completed"});return;
        }
      }
      throw Error();
    }
    if(!request){
      const models=(await agent.supportedModels()).filter(m=>/^[\w.:-]{1,100}$/.test(m.value)).map(m=>({id:m.value,name:m.displayName,mode:"agent",capabilities:["text"],available:true,evidence:"supportedModels",supportedReasoningEfforts:Array.isArray(m.supportedEffortLevels)?m.supportedEffortLevels.filter(x=>["low","medium","high","xhigh","max"].includes(x)):[]}));
      emit({type:"models",models});
      return;
    }
    if(pinned){
      const ir=await agent.initializationResult();
      if(ir.account?.apiProvider!=="firstParty" || !ir.account.subscriptionType ||
         ir.account.apiKeySource!=null || ir.account.tokenSource!=null ||
         !empty(ir.agents) || !empty(ir.commands) || ir.hooks_applied || ir.plugins_applied)
        return block("CLAUDE_ISOLATION_UNVERIFIED");
    }
    done(input.prompt);
    let streamed=false,session;
    const chunks=[];let bytes=0;
    for await(const m of agent){
      const reason=forbidden(m);
      if(reason)return block(reason);
      if(m.subtype!=="init" && "plugins" in m)return block("CLAUDE_PLUGINS_ACTIVE");
      // CLI 2.1.346 can invalidate the UI before init. Never forward these
      // notifications, treat them as init, or allow them to carry content.
      // The invalidate envelope carries an opaque UI event. Discard it entirely.
      // It cannot establish a session, supply model output or authorize a tool.
      if(!session && m.type==="system" && m.subtype==="ui_invalidate" &&
          Object.keys(m).every(k=>["type","subtype","event","uuid","session_id","written_at"].includes(k)))continue;
      if(!session && m.type==="system" && ["status","session_state_changed"].includes(m.subtype)
          && !["message","content","event","result","tools","plugins","mcp_servers","tool_use"].some(k=>k in m))continue;
      if(m.type==="system" && m.subtype==="init"){
        if(Array.isArray(m.plugins) && (pinned?!securityOnly(m):!empty(m.plugins)))
          return block("CLAUDE_PLUGINS_ACTIVE");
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
        if((bytes+=Buffer.byteLength(m.event.delta.text))>786432)throw Error();
        chunks.push(m.event.delta.text);streamed=true;
      }
      if(m.type==="result"){
        if(m.subtype!=="success"||m.is_error)throw Error();
        // Release only after a clean terminal event, including late hook checks.
        for(const text of chunks)emit({type:"text",text});
        if(!streamed && m.result)emit({type:"text",text:m.result});
        emit({type:"completed"});return;
      }
    }
    if(!session)return block("CLAUDE_ISOLATION_UNVERIFIED");
    throw Error();
  }finally{done(null);agent.close()}
}
try {
  const lines=createInterface({input:process.stdin,terminal:false});
  const {value}=await lines[Symbol.asyncIterator]().next();
  lines.close();
  await main(JSON.parse(value));
}catch{emit({type:"failed"});process.exitCode=1}
