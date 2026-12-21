import {useState,useEffect} from "react"
import {invoke} from "@tauri-apps/api/core"
const permissions = {
 screen:"查看屏幕", input:"键鼠控制", "clipboard.read":"读取剪贴板","clipboard.write":"写入剪贴板",
 terminal:"交互终端",exec:"执行命令","files.read":"读取文件","files.write":"写入文件",delete:"删除文件",
 forward:"远程 → 本机",reverse:"本机 → 远程",publish:"发布本机服务",persistent:"持久映射"
}
export default function Automation({zh,devices}:{zh:boolean,devices:{id:string,name:string}[]}){
 const t=(a:string,b:string)=>zh?a:b
 const [profile,P]=useState("codex"),[deviceId,D]=useState(""),[caps,C]=useState<string[]>([]),[state,S]=useState<any>(),[error,E]=useState(""),[config,B]=useState(""),[ports,F]=useState(""),[entries,G]=useState(""),[relay,R]=useState(false),[udp,U]=useState(false)
 const [path,installed]=useState("")
 const exporting=profile==="workbuddy"||profile==="custom"
 const call=(op:string,data={})=>invoke<any>("company",{op:"ai."+op,data:{profile,...data}})
 useEffect(()=>{let current=true;const refresh=()=>call("list").then(x=>{if(current)S(x)}).catch(e=>{if(current)E(String(e))});refresh();const timer=setInterval(refresh,4000);return()=>{current=false;clearInterval(timer)}},[profile])
 async function act(op:string,data={}){
 E("");try{const r=await call(op,data);if(op==="skill")installed(r.path);if(op==="bind")B(profile==="codex"?['[mcp_servers.skillto-n-vibe]',"command = "+JSON.stringify(r.command),"args = "+JSON.stringify(r.args),'[mcp_servers.skillto-n-vibe.env]',"SNV_BINDING = "+JSON.stringify(r.env.SNV_BINDING)].join("\n"):JSON.stringify({mcpServers:{["skillto-n-vibe"]:r}},null,2));S(await call("list"))}catch(e){E(String(e))}
 }
 return <div className="snvAi">
 <style>{'.snvAi section{padding:20px;border:1px solid #86999540;border-radius:16px;margin-bottom:16px}.snvAi h3{margin:0 0 14px}.snvAi :is(label,button,input,select){margin:5px}.snvAi label{display:inline-flex;align-items:center}.snvAi p{line-height:1.7;overflow-wrap:anywhere}.snvAi .primary{background:#068653;color:white}.snvAi textarea{width:100%;height:140px}'}</style>
 {error&&<p role="alert">{error}</p>}
 <section><h3>{t("本机 AI 访问","Local AI access")}</h3>
 <select value={profile} onChange={e=>{P(e.target.value);installed("");B("");S(null);C([]);D("")}}>{Object.entries({happy:"Happy · Vibe",codex:"Codex",claude:"Claude Code",workbuddy:"WorkBuddy",cursor:"Cursor",custom:t("其他","Other")}).map(([x,label])=><option key={x} value={x}>{label}</option>)}</select>
 <label><input type="checkbox" checked={!!state?.enabled} onChange={e=>act("enable",{enabled:e.target.checked})}/>{t("启用本机 MCP（所有配置）","Enable MCP for all profiles")}</label>
 {profile==="happy"?<button disabled={!state?.enabled} onClick={()=>act("launchHappy")}>{t("打开 Happy","Open Happy")}</button>:<button onClick={()=>{if(!state?.bound||confirm(t("原配置将失效，继续？","Invalidate previous key?")))act("bind")}}>{state?.bound?t("重置接入密钥","Rotate key"):t("生成接入配置","Create configuration")}</button>}
 {profile!=="happy"&&config&&<><p>{t("配置含私密密钥，仅复制到受信任的本地客户端。","Private key included. Only copy to a trusted local client.")}</p><textarea readOnly value={config} onFocus={e=>e.target.select()}/><button onClick={()=>B("")}>{t("隐藏","Hide")}</button></>}</section>
 {profile==="happy"?<section><h3>Happy · Vibe</h3><p>{t("从这里打开已验证的 Happy，自动使用当前账号和设备口令允许的 Vibe 项目。不会授予桌面、文件、终端或映射权限。","Open the verified Happy app here to use your account and passcode permissions for Vibe only.")}</p></section>:<>
 <section><h3>{t("安装和使用 Skill","Install and use the Skill")}</h3>
 <ol style={{lineHeight:1.8,paddingInlineStart:22}}>
 <li>{exporting?t("导出后，在技能管理中导入本地技能包。如需 ZIP，请压缩导出的文件夹，保留 SKILL.md 和子目录。","Export the folder and import it in Skills. If a ZIP is required, include SKILL.md and its subfolders."):t("安装到当前用户的技能目录。已有不同版本时将保留原文件。","Install for this user. Different existing files are preserved.")}
 <button onClick={()=>act("skill")}>{exporting?t("导出 Skill","Export Skill"):t("安装 Skill","Install Skill")}</button>{path&&<p>{path}</p>}</li>
 <li>{profile==="codex"?t("在上方生成配置，合并到 ~/.codex/config.toml。已配置时无需重置。","Generate the configuration above and merge into ~/.codex/config.toml. Keep existing bindings."):t("生成配置，将 skillto-n-vibe 添加到客户端本地 MCP 设置（stdio）。仅使用支持本地命令的版本。","Generate settings and add skillto-n-vibe in local MCP settings (stdio). Local command support is required.")}</li>
 <li>{t("MCP 默认仅本机开启。本人及共享电脑默认全部授权，可在下方关闭或限制。重启 AI 客户端并新建会话。Skill 提供操作说明，不能代替授权。","Local-only MCP and all capabilities for your own and shared computers are on by default. Review permissions below, restart your AI client and open a new chat. The Skill cannot grant access.")}</li>
 </ol>
 <p>{t("试着说「用 skillto-n-vibe 检查登录状态并列出已授权的电脑，暂不连接。」","Try “Use skillto-n-vibe to check sign-in and list authorized computers without connecting.”")}</p>
 </section>
 <section><h3>{t("授予设备权限","Device permissions")}</h3>
 <select value={deviceId} onChange={e=>{D(e.target.value);const g=state?.grants.find((item:any)=>item.deviceId===e.target.value);C(g?.caps??[]);F(g?.ports??"");G(g?.entries??"");R(!!g?.routes.includes("relay"));U(!!g?.protocols.includes("udp"))}}><option value="">{t("选择电脑","Choose device")}</option>{devices.map(d=><option value={d.id} key={d.id}>{d.name} · {d.id}</option>)}</select>
 <p>{t("仅本机绑定的 AI 可访问，局域网不可访问 MCP。本人和共享设备默认开放全部功能和端口，无需另行授权。请先在设备卡片验证口令，实际权限受口令限制。终端与命令权限允许以对端用户身份运行程序。","Only locally bound AI clients have access. Own and shared devices allow all capabilities and ports by default. Verify a passcode on the device card. Its scopes limit access. Shell access can run programs as the remote user.")}</p>
 {Object.entries(permissions).map(([k,v])=><label key={k}><input type="checkbox" checked={caps.includes(k)} onChange={e=>C(e.target.checked?[...caps,k]:caps.filter(i=>i!==k))}/>{zh?v:k}</label>)}
 <p><label><input type="checkbox" checked={relay} onChange={e=>R(e.target.checked)}/>{t("除直连外允许中继","Allow relay in addition to P2P")}</label></p>
 {caps.some(c=>["publish","forward","reverse"].includes(c))&&<p><label>{t("服务端口","Service ports")}<input placeholder="8080,9000-9010" value={ports} onChange={e=>F(e.target.value)}/></label><label>{t("入口端口","Entry ports")}<input placeholder="18080" value={entries} onChange={e=>G(e.target.value)}/></label><label><input type="checkbox" checked={udp} onChange={e=>U(e.target.checked)}/>TCP + UDP</label></p>}
 <button className="primary" disabled={!deviceId||!caps.length} onClick={()=>act("grant",{deviceId,caps,ports,entries,route:"direct",routes:relay?["direct","relay"]:["direct"],protocols:udp?["tcp","udp"]:["tcp"]})}>{t("保存并替换该设备授权","Save and replace device grant")}</button>
 {state?.grants.map((g:any)=><p key={g.deviceId}>{g.deviceId} · {g.implicit?t("默认全开","All enabled by default"):g.caps.join(", ")} · {g.routes.join("/")} {g.ports} / {g.entries}<button onClick={()=>{if(deviceId===g.deviceId){D("");C([])}act("revoke",{deviceId:g.deviceId})}}>{t("关闭此配置的访问","Disable for profile")}</button></p>)}</section>
 <section><h3>{t("会话与映射","Sessions and rules")}</h3>
 {state?.live.map((l:any)=><p key={l.id}>{l.device} · {l.kind}<button onClick={()=>act("takeover",{id:l.id})}>{t("停止","Stop")}</button></p>)}
 {state?.rules.map((r:any)=><p key={r.mappingId}>{r.deviceId} · {r.direction} · {r.protocol} {r.servicePort && r.servicePort+" → "}{r.entryPort} {r.web && "HTTP"}<button onClick={()=>act("forget",{id:r.mappingId})}>{t("移除规则","Remove rule")}</button></p>)}</section>
 </>}
 <section><h3>{t("最近操作","Recent activity")}</h3>{state?.log.map((l:any,i:number)=><p key={i}>{new Date(l.at*1000).toLocaleString()} · {l.device} · {l.tool} · {l.result}</p>)}</section>
 </div>
}
