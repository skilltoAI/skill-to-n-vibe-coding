// Deterministic local JSON-RPC peer. No SDK imports, credentials or network.
import { createInterface } from "node:readline";
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
const send = value => console.log(JSON.stringify(value));
const mode=process.argv[2];
if(mode==="models"){
  console.log("* gemini-fixture default\nnot-a-model\ngemini-fixture");
  process.exit(0);
}
let tid,resuming,image;
for await(const line of createInterface({input:process.stdin})){
  if(mode==="mock-agent"){
    const job=JSON.parse(line);
    if(job.op!=="create"||job.model!=="fixture"||job.persist!==true||job.prompt!=="test")process.exit(7);
    send({type:"started",id:job.resume||randomUUID()});
    send({type:"text",text:job.resume?"turn-two":"turn-one"});
    send({type:"completed"});
    break;
  }
  const {id,method,params:p}=JSON.parse(line);
  const answer=result=>send({id,result});
  if(mode==="acp"){
    if(method!=="initialize"||p.protocolVersion!==1||Object.keys(p.clientCapabilities).length)process.exit(3);
    answer({protocolVersion:1,agentCapabilities:{loadSession:true}});
    continue;
  }
  if(mode!=="app-server")process.exit(3);
  switch(method){
    case "initialize":answer({});break;
    case "initialized":break;
    case "account/read":answer({account:{type:"chatgpt"}});break;
    case "model/list":answer({data:[{model:"fixture",displayName:"Fixture",isDefault:true}],nextCursor:null});break;
    case "modelProvider/capabilities/read":answer({imageGeneration:true,webSearch:false});break;
    case "config/read":answer({config:{mcp_servers:{unrelated:{enabled:true}}}});break;
    case "thread/start":
    case "thread/resume":
      if (p.config["mcp_servers.unrelated.enabled"]!==false||p.sandbox!=="read-only") process.exit(4);
      resuming=method==="thread/resume";
      tid=resuming?p.threadId:randomUUID();
      image=p.config["features.image_generation"];
      if(image&&(resuming||p.ephemeral!==true||p.modelProvider!=="openai"||p.config["features.plugins"]!==false||p.config["features.shell_tool"]!==false))process.exit(8);
      answer({thread:{id:tid,ephemeral:!!p.ephemeral},modelProvider:p.modelProvider,model:p.model,cwd:p.cwd,approvalPolicy:"untrusted",sandbox:{type:"readOnly",networkAccess:false}});
      break;
    case "turn/start":{
      if(!tid||p.threadId!==tid)process.exit(5);
      const turn=randomUUID();
      answer({turn:{id:turn}});
      if(image){
        const variant=p.input[0].text;
        const item={id:"image-a",type:variant==="other"?"commandExecution":"imageGeneration",status:"completed",savedPath:"forbidden"};
        const deliver=(method,extra)=>send({method,params:{threadId:tid,turnId:turn,item:{...item,...extra}}});
        deliver("item/started",{});
        const result=readFileSync(new URL("./output.png",import.meta.url)).toString("base64");
        deliver("item/completed",variant==="id-only"?{fileId:"skip"}:variant==="failure"?{result,failure:{}}:{result});
      }else for(const delta of [resuming?"continued":"started","!"])send({method:"item/agentMessage/delta",params:{threadId:tid,turnId:turn,delta}});
      send({method:"turn/completed",params:{threadId:tid,turn:{id:turn,status:"completed"}}});
      break;
    }
    default: process.exit(6);
  }
}
