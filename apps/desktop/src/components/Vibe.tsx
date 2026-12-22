import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Panel } from "./DeviceGallery";
import "./vibe.css";
const call = <T,>(op: string, data = {}) => invoke<T>("company", { op, data });
type Model = {
  id: string;
  name: string;
  available: boolean;
  capabilities: string[];
};
type Item = {
  toolId?: string;
  key?: string;
  id?: string;
  path?: string;
  title?: string;
  offset?: number;
  sessions?: Item[];
  updatedAt: number;
  projectId?: string;
  sessionId?: string;
  name?: string;
};
type Page = { partial?:boolean; items: Item[]; more?: boolean; nextCursor?: string };
type Tool = {
  actions?: string[];
  id: string;
  name: string;
  models: Model[];
  projectCount: number;
};
type Device = {
  deviceId: string;
  name: string;
  tools: Tool[];
  online: boolean;
  actions: string[];
  grantId: string;
  revision: string;
  route?: string;
};
export type Scope = {
  management?: string[];
  registrationPaths?: string[];
  extra?: Scope[];

  models: Model[];
  projects: Item[];
  actions: string[];
  toolId?: string;
};
export const blank = (): Scope => ({

  toolId: "codex",
  models: [],
  projects: [],
  actions: ["titles", "create", "continue"],
});
const t = (zh: boolean, cn: string, en: string) => (zh ? cn : en);
const actions: Record<string, string[]> = {
  titles: ["会话标题", "Titles"],
  create: ["新任务", "New task"],
  continue: ["续聊", "Continue"],
  history: ["完整对话", "Conversation history"],
  approval: ["受限文本模式审批", "Restricted text approval"],
  path: ["项目路径", "Project paths"],
};
const label = (zh: boolean, x: string) => actions[x]?.[zh ? 0 : 1] ?? x;

export type Review = {
  recipient:string;
  token: string;

  model: string;
  kind: string;
  cwd: string;
  prompt: string;
  resuming: boolean;
};
export function VibePolicy({
  zh,
  policy,
  supported,
}: {
  zh: boolean;
  policy: number;
  supported: boolean;
}) {
  const [error, set] = useState(""),
    [busy, lock] = useState(false),
    [mask, update] = useState(policy);
  useEffect(() => update(policy), [policy]);
  return (
    <section>
      <h3>Vibe</h3>
      {!supported ? (
        <p>
          {t(
            zh,
            "控制服务尚未支持 Vibe 授权",
            "Vibe requires a control server upgrade",
          )}
        </p>
      ) : (
        <div className="nvrow">
          {[4096, 8192].map((bit, i) => (
            <label key={bit}>
              <input
                type="checkbox"
                checked={!!(mask & bit)}
                disabled={busy}
                onChange={() => {
                  lock(true);
                  set("");
                  call<{ mask: number }>("vibePolicy", {
                    mask: (mask & 12288) ^ bit,
                  })
                    .then((v) => update(v.mask))
                    .catch((e) => set(String(e)))
                    .finally(() => lock(false));
                }}
              />
              {i
                ? t(zh, "允许本机提供 Vibe", "Provide Vibe")
                : t(zh, "接收其他设备的 Vibe", "Receive Vibe")}
            </label>
          ))}
        </div>
      )}
      <p>
        {t(
          zh,
          "同账号默认免口令。跨账号可组合授权多项业务，临时口令不含 Vibe。",
          "Your devices connect automatically by default. Other accounts can use a combined passcode. Temporary codes exclude Vibe.",
        )}
      </p>
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
export function Models({
  zh,
  value,
  change,
  round = 0,
  tool = value?.toolId ?? "codex",
}: {
  zh: boolean;
  value?: Scope;
  change?: (v: Scope) => void;
  round?: number;
  tool?: string;
}) {
  const [models, set] = useState<Model[]>(),
    [failed, fail] = useState(false);
  useEffect(() => {
    let alive = true;
    fail(false);
    set(undefined);
    if (tool === "claude") return;
    call<Model[]>("vibeModels", { tool }).then(
      (m) => {
        if (alive) set(m);
      },
      () => {
        if (alive) fail(true);
      },
    );
    return () => {
      alive = false;
    };
  }, [round, tool]);
  const [busy, lock] = useState(false);
  if (tool === "claude" && !models)
    return (
      <button
        type="button"
        disabled={busy}
        onClick={async () => {
          if (
            !window.confirm(
              t(
                zh,
                "只查一次 Claude 模型，不发送对话。Mac 会更新已配置的同账号设备模型清单，口令权限不变。继续吗？",
                "Query Claude models once without sending a message? On Mac this updates the configured same-account device list. Passcode permissions stay unchanged.",
              ),
            )
          )
            return;
          lock(true);
          fail(false);
          try {
            set(await call<Model[]>("vibeModels", { tool, confirmed: true }));
          } catch {
            fail(true);
          } finally {
            lock(false);
          }
        }}
      >
        {busy
          ? "…"
          : failed
            ? t(zh, "读取失败，重新授权", "Unavailable. Authorize retry")
            : t(zh, "单次查询 Claude 模型", "Query Claude models once")}
      </button>
    );
  if (failed || models?.length === 0)
    return <small>{t(zh, "未取得模型清单", "Model list unavailable")}</small>;
  if (!models) return <small>{t(zh, "读取模型中…", "Reading models…")}</small>;
  return (
    <details open={!!value} className="vb-tree">
      <summary>
        {t(zh, "模型", "Models")} · {models.length}
      </summary>
      {value && change && <label><input type="checkbox" checked={models.every(m=>value.models.some(x=>x.id===m.id))} onChange={e=>change({...value,models:e.target.checked?models:[]})}/>{t(zh,"全选当前模型","Select all listed models")} · {value.models.length}/{models.length}</label>}
      {models.map((m) => (
        <label key={m.id}>
          {value && change && (
            <input
              type="checkbox"
              checked={value.models.some((x) => x.id === m.id)}
              onChange={(e) =>
                change({
                  ...value,
                  models: e.target.checked
                    ? [...value.models, m]
                    : value.models.filter((x) => x.id !== m.id),
                })
              }
            />
          )}{" "}
          {m.name} ·{" "}
          {m.capabilities.includes("image")
            ? t(
                zh,
                "内建生图 · 单独授权 · 逐次批准",
                "Built-in images · separate grant and approval per request",
              )
            : m.capabilities.join(", ")}{" "}
          ·{" "}
          {m.available
            ? t(zh, "可尝试", "Listed")
            : t(zh, "未就绪", "Unavailable")}
        </label>
      ))}
      <small>
        {t(
          zh,
          tool === "codex" &&
            !models.some((m) => m.capabilities.includes("image"))
            ? "未发现可用的内建生图接口。未发起推理。"
            : "来自工具接口，未发起推理。",
          tool === "codex" &&
            !models.some((m) => m.capabilities.includes("image"))
            ? "Built-in image generation unavailable. No inference."
            : "Interface listing only. No inference.",
        )}
      </small>
    </details>
  );
}
function ResourceEditor({value,zh,change}:{value:Scope;zh:boolean;change:(s:Scope)=>void}){
  const [items,setItems]=useState<Item[]>([]),[error,fail]=useState(false),[busy,lock]=useState(true),[retry,again]=useState(0);
  useEffect(()=>{
    let live=true;
    lock(true);fail(false);setItems([]);
    (async()=>{
      const result=new Map<string,Item>();
      for(let offset=0;live;offset+=5){
        const p=await call<Page>("vibeHistory",{tool:value.toolId,offset});
        if(p.partial || (p.more && p.items.length!==5)) throw Error();
        for(const item of p.items){
          if(!item.key || result.has(item.key)) throw Error();
          result.set(item.key,{...item,offset});
        }
        if(!p.more)break;
      }
      if(live)setItems([...result.values()]);
    })().catch(()=>{if(live)fail(true)}).finally(()=>{if(live)lock(false)});
    return ()=>{live=false};
  },[value.toolId,retry]);
  const selected=new Set(value.projects.map(x=>x.key));
  return <div>
    <Models zh={zh} value={value} change={change}/>
    <details open className="vb-tree"><summary>{t(zh,"项目","Projects")} · {value.projects.length}/{items.length}</summary>
      {error?<button type="button" onClick={()=>again(retry+1)}>{t(zh,"未能读取全部项目，重试","Incomplete list. Retry")}</button>:busy?"…":!items.length?t(zh,"暂无项目","No projects"):<>
        <label><input type="checkbox" checked={items.every(x=>selected.has(x.key))} onChange={e=>change({...value,projects:e.target.checked?items:[]})}/>{t(zh,"全选当前项目","Select all current projects")}</label>
        {items.map(x=><label key={x.key}><input type="checkbox" checked={selected.has(x.key)} onChange={e=>change({...value,projects:e.target.checked?[...value.projects,x]:value.projects.filter(y=>y.key!==x.key)})}/>{x.path||x.key}</label>)}
      </>}
    </details>
  </div>
}
export function VibeEditor({value,change,zh}:{value:Scope;change:(s:Scope)=>void;zh:boolean}){
  const names:Record<string,string>={codex:"Codex",claude:"Claude Code",antigravity:"Antigravity"};
  const all:Scope[]=[{...value,extra:undefined},...(value.extra??[])].filter(s=>Object.keys(names).includes(s.toolId??""));
  const update=(xs:Scope[])=>change({...xs[0],extra:xs.slice(1)});
  const ids=Object.keys(names);
  return <div className="vb-editor">
    <small>{t(zh,"此口令仅包含勾选的项目及其已有和新增会话，能力以工具支持为准。可执行项目继承原生工具、插件和技能权限，可能访问项目外资源。新增工具、模型和项目需另选。","Only checked projects and their sessions are included. Executable projects inherit native tools, plugins and skills, which may access resources outside the project. Select new tools, models and projects separately.")}</small>
    <div className="nvrow">
      <label><input type="checkbox" checked={all.length===ids.length} onChange={e=>update(e.target.checked?ids.map(id=>all.find(x=>x.toolId===id)??{...blank(),toolId:id}):[{...blank(),toolId:""}])}/>{t(zh,"全选工具","All tools")} · {all.length}/{ids.length}</label>
      {ids.map(id=><label key={id}><input type="checkbox" checked={all.some(x=>x.toolId===id)} onChange={e=>update(e.target.checked?[...all,{...blank(),toolId:id}]:all.length===1?[{...blank(),toolId:""}]:all.filter(x=>x.toolId!==id))}/>{names[id]}</label>)}
    </div>
    {all.map((s,i)=><details key={s.toolId} open><summary>{names[s.toolId!]} · {s.models.length} {t(zh,"模型","models")} · {s.projects.length} {t(zh,"项目","projects")}</summary>
      <ResourceEditor zh={zh} value={s} change={next=>update(all.map((x,j)=>i===j?next:x))}/>
    </details>)}
  </div>
}
export function useCatalog(self: string, enabled: boolean, version: string) {
  const [data, set] = useState<Device[]>([]);
  useEffect(() => {
    let alive = true;
    set([]);
    if (!self || !enabled) return;
    const refresh = async () => {
      try {
        const result = await call<{ devices: Device[] }>("vibeCatalog");
        if (alive) set(result.devices);
      } catch {
        if (alive) set([]);

      }
    };
    void refresh();
    return () => {
      alive = false;
    };
  }, [self, enabled, version]);
  return data;
}
function useDirectory(d: Device, toolId: string, project?: string) {
  const [items, set] = useState<Item[]>([]),
    [cursor, page] = useState<string>(),
    [more, next] = useState<string>(),
    [query, search] = useState(""),
    [error, fail] = useState(false),
    [busy, lock] = useState(true);
  useEffect(() => {
    let alive = true;
    lock(true);
    fail(false);
    if (!toolId) return;
    const timer = setTimeout(
      () =>
        call<Page>(project ? "vibeSessions" : "vibeProjects", {
          deviceId: d.deviceId,
          grantId: d.grantId,
          revision: d.revision,
          toolId,
          projectId: project,
          cursor,
          query,
        })
          .then(
            (p) => {
              if (alive) {
                set((prev) => (cursor ? [...prev, ...p.items] : p.items));
                next(p.nextCursor);
              }
            },
            () => {
              if (alive) {
                set([]);
                fail(true);
                next(undefined);
              }
            },
          )
          .finally(() => {
            if (alive) lock(false);
          }),
      200,
    );
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [d.deviceId, d.grantId, d.revision, toolId, project, cursor, query]);
  return {
    items,
    more,
    error,
    busy,
    query,
    page,
    find: (text: string) => {
      set([]);
      search(text);
      page(undefined);
      next(undefined);
    },
  };
}
type Directory = ReturnType<typeof useDirectory>;
function DirectoryView({
  data,
  zh,
  sessions,
  children,
}: {
  data: Directory;
  zh: boolean;
  sessions?: boolean;
  children: React.ReactNode;
}) {
  const { items, error, busy, query, more, page, find } = data;
  return (
    <div className="vb-tree">
      <input
        type="search"
        placeholder={
          sessions
            ? t(zh, "搜索授权会话", "Find sessions")
            : t(zh, "搜索授权项目", "Find projects")
        }
        value={query}
        onChange={(e) => find(e.target.value)}
      />
      {children}
      {error ? (
        t(zh, "无法读取授权目录", "Directory unavailable")
      ) : busy ? (
        "…"
      ) : more ? (
        <button onClick={() => page(more)}>
          {t(zh, "再加载 5 项", "Load 5 more")}
        </button>
      ) : !items.length ? (
        t(zh, "暂无记录", "No records")
      ) : null}
    </div>
  );
}
function Remote({
  zh,
  d,
  tool,
  project,
  shared,
}: {
  zh: boolean;
  d: Device;
  tool: Tool;
  project?: string;
  shared?: Directory;
}) {
  const data = useDirectory(d, shared ? "" : tool.id, project);
  const items = shared
    ? shared.items.filter((v) => v.toolId === tool.id)
    : data.items;
  const content = items.map((v) =>
    project ? (
      <div key={v.sessionId}>
        {v.title || v.sessionId?.slice(0, 8)}{" "}
        <small>{new Date(v.updatedAt).toLocaleString()}</small>
      </div>
    ) : (
      <Branch key={v.projectId} name={v.path || v.name || "—"}>
        {(tool.actions ?? d.actions).includes("titles") ? (
          <Remote zh={zh} d={d} tool={tool} project={v.projectId} />
        ) : (
          t(zh, "未授权标题", "Titles private")
        )}
      </Branch>
    ),
  );
  if (shared)
    return items.length ? (
      <div className="vb-tree">{content}</div>
    ) : (
      <small>
        {t(
          zh,
          "当前列表中无此工具的项目",
          "No projects for this tool in these results",
        )}
      </small>
    );
  return (
    <DirectoryView data={data} zh={zh} sessions={!!project}>
      {content}
    </DirectoryView>
  );
}
function Branch({
  name,
  children,
}: {
  name: string;
  children: React.ReactNode;
}) {
  const [open, set] = useState(false);
  return (
    <details onToggle={(e) => set(e.currentTarget.open)}>
      <summary>{name}</summary>
      {open && children}
    </details>
  );
}
function Detail({ d, zh }: { d: Device; zh: boolean }) {
  const multi = d.tools.length > 1;
  const data = useDirectory(d, multi ? "*" : "");
  const tree = d.tools.map((tool) => (
    <Branch name={tool.name} key={tool.id}>
      {d.tools.length > 1 && (
        <small>
          {(tool.actions ?? []).map((a) => label(zh, a)).join(" / ")}
        </small>
      )}
      <div className="vb-tree">
        <details>
          <summary>
            {t(zh, "模型", "Models")} · {tool.models.length}
          </summary>
          {tool.models.map((m) => (
            <div key={m.id}>
              {m.name} ·{" "}
              {m.available
                ? m.capabilities.join(", ")
                : t(zh, "未就绪", "Unavailable")}
            </div>
          ))}
        </details>
        <Branch name={t(zh, "项目", "Projects") + " · " + tool.projectCount}>
          <Remote d={d} tool={tool} zh={zh} shared={multi ? data : undefined} />
        </Branch>
      </div>
    </Branch>
  ));
  return (
    <div className="vb-tree">
      <small>
        {d.deviceId} · {d.route} {d.tools.length === 1 ? "· " : ""}
        {d.tools.length === 1 && d.actions.map((x) => label(zh, x)).join(" / ")}
      </small>
      {multi ? (
        <DirectoryView data={data} zh={zh}>
          {tree}
        </DirectoryView>
      ) : (
        tree
      )}
    </div>
  );
}
function Route({ d, zh }: { d: Device; zh: boolean }) {
  const [message, set] = useState("");
  const relay = d.route !== "relay";
  return (
    <div>
      <button
        type="button"
        onClick={async () => {
          if (
            relay &&
            !window.confirm(
              t(
                zh,
                "按会员规则计量，授权本口令今后常驻使用中继？",
                "Use metered relay for this grant, including automatic reconnections?",
              ),
            )
          )
            return;
          try {
            await call("vibeRoute", {
              grantId: d.grantId,
              route: relay ? "relay" : "direct",
              confirm: relay,
            });
            set(t(zh, "正在重新连接", "Reconnecting"));
          } catch (e) {
            set(String(e));
          }
        }}
      >
        {relay
          ? t(zh, "切换至中继", "Use relay")
          : t(zh, "切换至直连", "Use direct")}
      </button>{" "}
      {message}
    </div>
  );
}
export function VibeStats({ zh, d }: { zh: boolean; d?: Device }) {
  const [open, set] = useState(false);
  const count = d?.tools.reduce((n, m) => n + m.models.length, 0) ?? 0,
    projects = d?.tools.reduce((n, m) => n + m.projectCount, 0) ?? 0;
  return (
    <>
      <button
        className="vb-stats"
        type="button"
        disabled={!d}
        onClick={() => set(true)}
      >
        <strong>
          Vibe ·{" "}
          {!d
            ? t(zh, "未授权", "Unshared")
            : d.online
              ? t(zh, "在线", "Online")
              : t(zh, "离线", "Offline")}
        </strong>
        {d?.online && (
          <small>
            {zh
              ? `${d.tools.length} 工具 · ${count} 模型 · ${projects} 项目`
              : `${d.tools.length} tools · ${count} models · ${projects} projects`}
          </small>
        )}
      </button>
      {d && open && (
        <Panel title={d.name + " · Vibe"} busy={false} close={() => set(false)}>
          <Route key={d.route} d={d} zh={zh} />
          {d.online ? (
            <Detail d={d} zh={zh} />
          ) : (
            t(zh, "授权通道离线", "Channel offline")
          )}
        </Panel>
      )}
    </>
  );
}
export function VibeDirectory({ zh, data }: { zh: boolean; data: Device[] }) {
  return (
    <section className="vb-directory">
      <h3>
        {t(zh, "跨设备 Vibe", "Vibe across devices")} · {data.length}
      </h3>
      {!data.length && (
        <p>
          {t(
            zh,
            "暂无授权设备。请在「共享本机」开启接收，再用 Vibe 专用口令配对。",
            "Enable receiving in Share this PC and pair using a Vibe passcode.",
          )}
        </p>
      )}
      {data.map((d) => (
        <Branch
          key={d.grantId}
          name={
            d.name +
            " · " +
            (d.online ? t(zh, "在线", "Online") : t(zh, "离线", "Offline"))
          }
        >
          {d.online && <Detail zh={zh} d={d} />}
        </Branch>
      ))}
    </section>
  );
}
