import { invoke } from "@tauri-apps/api/core";
import { ready } from "../components/Company";
import { api, type ServerConfig } from "./api";
import { openSession, openTerminal } from "./actions";
import { presetSettings } from "./presets";
import { store } from "./store";

export const deviceWindow = !!(globalThis as {__SNV_DEVICE__?:boolean}).__SNV_DEVICE__;
type Launch = {
  target:string; kind:"desktop"|"terminal"; line:string; cfg:ServerConfig;
  res:{server:string;pairing:string;code:string};
};
export function receiveSessions(){
  let disposed=false;
  let busy=false;
  const closed = async (kind:string) => {
    await invoke("device_event",{done:kind});
    if(!store.get().sessions.some(s=>s.state!=="closed")) {
      const close=setInterval(()=>{
        if(busy)return;
        clearInterval(close);
        if(!disposed && !store.get().sessions.some(s=>s.state!=="closed")) void api.frame?.destroy();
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
      const {kind,res,cfg,line,target}=event;
      const {server,pairing,code}=res;
      document.title=target+" · skillto-n-vibe";
      sessionStorage.setItem("snv.route."+server,line);
      try {
        store.configureServers(await api.appInfo(),cfg,server);
        store.setRoute("relayOnly");
        await ready(server);
        if(kind==="terminal")await openTerminal(code,{server,pairing});
        else await openSession(code,presetSettings("smooth","h264"),{server,pairing});
        const active=()=>store.get().sessions.some(s=>s.server===server&&s.state!=="closed");
        if(!active()) throw Error("连接未建立");
        const off=store.subscribe(()=>{
          if(active())return;
          off();
          const tab=store.get().sessions.find(s=>s.server===server);
          if(tab) queueMicrotask(()=>store.remove(tab.id));
          sessionStorage.removeItem("snv.route."+server);
          void closed(kind);
        });
      } catch(e) {
        window.alert(String(e));
        busy=false;
        await closed(kind);
      }
    } finally { busy=false; }
  },200);
  return ()=>{disposed=true;clearInterval(timer)};
}
