import { invoke } from "@tauri-apps/api/core";
import { ready } from "../components/Company";
import { api, type ServerConfig } from "./api";
import { openSession, openTerminal } from "./actions";
import { presetSettings } from "./presets";
import { isDesktop, store } from "./store";

export const deviceWindow = !!(globalThis as {__SNV_DEVICE__?:boolean}).__SNV_DEVICE__;
type Launch = {
  replace?:string; recoverable?:boolean; target:string; kind:"desktop"|"terminal"; line:string; cfg:ServerConfig;
  res:{server:string;pairing:string;code:string};
};
export function receiveSessions(){
  let disposed=false;
  let busy=false;
  let direct="";
  let sync=true;
  const retry=setInterval(()=>{
    const current=store.get().sessions.find(s=>s.server===direct);
    if(current && isDesktop(current) && current.viewOnly)return;
    if(direct && !busy && !disposed) void invoke("device_event",{done:"retry:"+direct});
  },4000);
  const watchers=new Map<string,()=>void>();
  const closed = async (kind:string) => {
    await invoke("device_event",{done:kind});
    if(!direct && !store.get().sessions.some(s=>s.state!=="closed")) {
      const close=setInterval(()=>{
        if(busy)return;
        clearInterval(close);
        if(!disposed && !direct && !store.get().sessions.some(s=>s.state!=="closed")) void api.frame?.destroy();
      },350);
    }
  };
  const timer=setInterval(async()=>{
    if(disposed||busy)return;
    busy=true;
    try {
      const event=await invoke<Launch|{focus:string}|null>("device_event");
      if(!event||disposed)return;
      if("focus" in event){
        const tab=store.get().sessions.find(s=>s.server===event.focus);
        if(tab) store.setView(tab.id);
        return;
      }
      if(event.replace){
        if(event.replace!==direct){await closed("desktop");return}
        watchers.get(direct)?.();
        watchers.delete(direct);
        const previous=store.get().sessions.find(s=>s.server===direct);
        if(previous && isDesktop(previous)){
          if(previous.viewOnly){
            await invoke("device_event",{done:"failed:"+event.res.server});
            direct="";
            store.remove(previous.id);
            await closed("desktop");
            return;
          }
          sync=previous.clipboardSync;
          store.remove(previous.id);
        }
        sessionStorage.removeItem("snv.route."+direct);
      }
      const {kind,res,cfg,line,target}=event;
      const {server,pairing,code}=res;
      if(event.recoverable) direct=server;
      document.title=target+" · skillto-n-vibe";
      sessionStorage.setItem("snv.route."+server,line);
      try {
        store.configureServers(await api.appInfo(),cfg,server);
        store.setRoute("relayOnly");
        await ready(server);
        if(kind==="terminal")await openTerminal(code,{server,pairing});
        else await openSession(code,presetSettings("smooth","h264"),{server,pairing,clipboardSync:event.replace?sync:true});
        const active=()=>store.get().sessions.some(s=>s.server===server&&s.state!=="closed");
        if(!active()) throw Error("连接未建立");
        const off=store.subscribe(()=>{
          if(active())return;
          const tab=store.get().sessions.find(s=>s.server===server);
          if(tab && direct===server)return;
          if(direct===server)direct="";
          off();
          watchers.delete(server);
          if(tab) queueMicrotask(()=>store.remove(tab.id));
          sessionStorage.removeItem("snv.route."+server);
          void closed(kind);
        });
        watchers.set(server,off);
      } catch(e) {
        if(event.replace){
          await invoke("device_event",{done:"failed:"+server});
          return;
        }
        if(direct===server)direct="";
        window.alert(String(e));
        busy=false;
        await closed(kind);
      }
    } finally { busy=false; }
  },200);
  return ()=>{disposed=true;clearInterval(timer);clearInterval(retry);watchers.forEach(off=>off())};
}
