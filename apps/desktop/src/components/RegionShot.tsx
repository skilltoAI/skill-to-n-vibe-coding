import { useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t } from "../lib/i18n";
import { api } from "../lib/api";

export function RegionShot({finish}:{finish:(message:string|null)=>void}) {
  const ref=useRef<HTMLCanvasElement>(null);
  const start=useRef<number[]|null>(null);
  const [box,setBox]=useState<number[]>([]);
  const done=useRef(false);
  useLayoutEffect(()=>{
    const canvas=ref.current!;
    const stage=canvas.parentElement!;
    const bounds=stage.getBoundingClientRect();
    const sources=Array.from(stage.querySelectorAll<HTMLCanvasElement>(".canvas-host canvas"))
      .map(c=>({c,r:c.getBoundingClientRect()})).filter(({c,r})=>r.width && r.height && c.width && c.height);
    if(!sources.length){finish(t("session.shotFailed"));return}
    const scale=Math.min(4,Math.max(1,...sources.map(({c,r})=>c.width/r.width)),Math.sqrt(16000000/(bounds.width*bounds.height)));
    canvas.width=Math.round(bounds.width*scale);
    canvas.height=Math.round(bounds.height*scale);
    const ctx=canvas.getContext("2d")!;
    ctx.scale(scale,scale);
    ctx.fillRect(0,0,bounds.width,bounds.height);
    for(const {c,r} of sources)ctx.drawImage(c,r.left-bounds.left,r.top-bounds.top,r.width,r.height);
    const cancel=()=>{if(!done.current)finish(null)};
    const key=(e:KeyboardEvent)=>{e.preventDefault();e.stopImmediatePropagation();if(e.key==="Escape")cancel()};
    window.addEventListener("keydown",key,true);
    window.addEventListener("keyup",key,true);
    window.addEventListener("resize",cancel);
    return ()=>{window.removeEventListener("keydown",key,true);window.removeEventListener("keyup",key,true);window.removeEventListener("resize",cancel)};
  },[]);
  function region(x:number,y:number){
    const [a,b]=start.current!;
    const c=ref.current!;
    x=Math.max(0,Math.min(x,c.clientWidth));y=Math.max(0,Math.min(y,c.clientHeight));
    return [Math.min(a,x),Math.min(b,y),Math.abs(a-x),Math.abs(b-y)];
  }
  return <>
    <canvas ref={ref} style={{position:"absolute",inset:0,width:"100%",height:"100%",zIndex:100,cursor:"crosshair",touchAction:"none"}}
      onPointerDown={e=>{if(e.button || done.current)return;e.currentTarget.setPointerCapture(e.pointerId);start.current=[e.nativeEvent.offsetX,e.nativeEvent.offsetY]}}
      onPointerMove={e=>{if(start.current)setBox(region(e.nativeEvent.offsetX,e.nativeEvent.offsetY))}}
      onPointerCancel={()=>finish(null)}
      onPointerUp={async e=>{
        if(!start.current || done.current)return;
        const [x,y,w,h]=region(e.nativeEvent.offsetX,e.nativeEvent.offsetY);
        start.current=null;
        if(w<2||h<2){setBox([]);return}
        done.current=true;
        try{
          const c=e.currentTarget, out=document.createElement("canvas");
          const sx=c.width/c.clientWidth,sy=c.height/c.clientHeight;
          out.width=Math.max(1,Math.round(w*sx));out.height=Math.max(1,Math.round(h*sy));
          out.getContext("2d")!.drawImage(c,x*sx,y*sy,w*sx,h*sy,0,0,out.width,out.height);
          const png=new Promise<Blob>((resolve,reject)=>out.toBlob(b=>b?resolve(b):reject(),"image/png"));
          if(api.kind==="web")await navigator.clipboard.write([new ClipboardItem({"image/png":png})]);
          else await invoke("copy_region",new Uint8Array(await (await png).arrayBuffer()));
          finish(t("session.shotCopied"));
        }catch{finish(t("session.shotFailed"))}
      }}/>
    <div style={{position:"absolute",inset:0,zIndex:101,pointerEvents:"none",overflow:"hidden"}}>
      <div style={{position:"absolute",left:box[0]??0,top:box[1]??0,width:box[2]??0,height:box[3]??0,outline:"2px solid #47bdff",boxShadow:"0 0 0 20000px #09132866"}}/>
      <span style={{position:"absolute",top:12,left:"50%",transform:"translateX(-50%)",background:"#132239ed",color:"white",padding:"6px 12px",borderRadius:6}}>{t("session.shotHint")}</span>
    </div>
  </>;
}
