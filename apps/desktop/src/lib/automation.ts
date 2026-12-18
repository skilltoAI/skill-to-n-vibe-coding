import {invoke,isTauri} from "@tauri-apps/api/core"
import {listen} from "@tauri-apps/api/event"
import {ready} from "../components/Company"
import {api} from "./api"
import {openSession,openTerminal,closeTab} from "./actions"
import {presetSettings} from "./presets"
import {store} from "./store"
import {aiServers} from "./aiServers"

const delay=(ms:number)=>new Promise(r=>setTimeout(r,ms))
const links=new Map<string,string>()
const frames=new Map<string,{frameId:string,index:number,width:number,height:number,w:number,h:number,at:number,signature:string}>()
function session(id:string){return store.get().sessions.find(s=>s.server===links.get(id))}
async function action(id:string,op:string,a:any){
 if(op==="open"){
 const r=a.connection,server=r.server
 links.set(id,server);aiServers.add(server)
 const app=await api.appInfo(),cfg=await api.serverSettings!.get()
 store.configureServers(app,cfg,server);store.setRoute("relayOnly")
 await ready(server)
 if(!links.has(id))throw Error()
 const opt={server,pairing:r.pairing}
 if(a.kind==="terminal")await openTerminal(r.code,opt)
 else await openSession(r.code,presetSettings("smooth","h264"),opt)
 for(let i=0;i<140&&links.has(id);i++){
 const s=session(id)
 if(s?.kind==="terminal"&&s.termState==="choosing")s.choose()
 if(s&&(s.kind==="terminal"?s.termState==="open":s.state==="live"))return {connected:true}
 await delay(100)
 }
 throw Error()
 }
 const s=session(id)
 if(!s)throw Error()
 if(s.kind==="terminal"){
 if(s.termState!=="open")throw Error()
 if(op==="snv_term_read"){
 const start=s.aiOffset-s.aiLog.length,cursor=Math.max(start,a.cursor??0)
 return {text:s.aiLog.slice(cursor-start),cursor:s.aiOffset,truncated:start>(a.cursor??0)}
 }
 s.aiSend(op==="snv_term_interrupt"?"\x03":a.text)
 return {sent:true}
 }
 if(s.state!=="live")throw Error()
 const screens=s.aiScreens()
 if(op==="snv_displays")return {displays:screens.map((c,i)=>({displayId:String(i),width:c.width,height:c.height}))}
 const prev=frames.get(id)
 const index=Number(a.displayId??prev?.index??0),c=screens[index]
 if(!c||!c.width||!c.height)throw Error()
 function capture(max:number){
 const img=document.createElement("canvas")
 img.width=Math.min(max,c.width);img.height=Math.max(1,Math.round(c.height*img.width/c.width))
 img.getContext("2d")!.drawImage(c,0,0,img.width,img.height)
 return img
 }
 const sample=()=>capture(64).toDataURL()
 if(op==="snv_wait"){
 if(a.until==="connected")return {connected:true}
 if(a.frameId&&a.frameId!==prev?.frameId)return {failure:"STALE_FRAME"}
 const until=Date.now()+Math.min(25000,a.timeoutMs??5000)
 let last=prev?.signature??sample(),n=0
 do{await delay(200);const now=sample();n=now===last?n+1:0
 if(a.until==="screen-stable"?n>=3:now!==last)return {matched:true}
 last=now}while(Date.now()<until&&session(id)===s)
 return {matched:false}
 }
 if(op!=="snv_screen"){
 if(s.viewOnly)return {failure:"VIEW_ONLY"}
 if(op==="snv_type")s.sendText(a.text)
 else if(op==="snv_key")s.sendCombo(a.keys)
 else if(op==="snv_mouse"){
 if(!prev||prev.frameId!==a.frameId||Date.now()-prev.at>15000||prev.w!==c.width||prev.h!==c.height)return {failure:"STALE_FRAME"}
 const move=(x:number,y:number)=>{
 if(!(x>=0&&y>=0&&x<prev.width&&y<prev.height))throw Error()
 return {type:"mouseMove" as const,x:x/prev.width,y:y/prev.height,stream:index}}
 const button=(down:boolean)=>({type:"mouseButton" as const,button:a.button??"left",down})
 const events=[move(a.x,a.y),...(a.action==="scroll"?[{type:"wheel" as const,dx:0,dy:a.deltaY??0}]:a.action==="move"?[]:[button(true),...(a.action==="drag"?[move(a.toX,a.toY)]:[]),button(false),...(a.action==="double"?[button(true),button(false)]:[])])]
 s.aiInput(events)
 }else throw Error()
 if(!a.look)return {sent:true}
 await delay(180)
 }
 if(session(id)!==s)throw Error()
 const img=capture(Math.max(64,Math.min(1920,a.maxWidth??1280)))
 const frameId=crypto.randomUUID(),width=img.width,height=img.height
 frames.set(id,{frameId,index,width,height,w:c.width,h:c.height,at:Date.now(),signature:sample()})
 const mime=a.format==="png"?"image/png":"image/jpeg"; return {frameId,width,height,displayId:String(index),remoteWidth:c.width,remoteHeight:c.height,image:{mime,base64:img.toDataURL(mime,Math.min(95,Math.max(20,a.quality??78))/100).split(",")[1]}}
}
export function mountAI(){
 if(!isTauri())return
 const listeners=[
 listen("snv-panel",()=>window.dispatchEvent(new Event("snv-panel"))),
 listen<string>("snv-closed",({payload:id})=>{const s=session(id);if(s)closeTab(s.id);aiServers.delete(links.get(id)!);links.delete(id);frames.delete(id)}),
 listen<any>("snv-action",async({payload:p})=>{
 const value=await action(p.sessionId,p.op,p.args).catch(()=>({failure:"MEDIA_UNAVAILABLE"}))
 await invoke("company",{op:"ai.result",data:{id:p.id,value}})
 })]
 return ()=>{listeners.forEach(p=>void p.then(off=>off()))}
}