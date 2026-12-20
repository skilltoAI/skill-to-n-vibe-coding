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
type Page = { items: Item[]; more?: boolean; nextCursor?: string };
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
  recipient: string;
  models: Model[];
  projects: Item[];
  actions: string[];
  toolId?: string;
};
export const blank = (): Scope => ({
  recipient: "",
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
  approval: ["每轮须本机批准", "Approve each turn locally"],
  path: ["项目路径", "Project paths"],
};
const management: Record<string, string[]> = {
  "project.register": ["注册指定目录", "Register approved folders"],
  "project.update": ["更改共享显示名", "Rename shared project"],
  "project.unshare": ["解除项目共享", "Unshare project"],
  "session.hide": ["对接收端隐藏会话", "Hide for recipient"],
  "session.rename": ["修改原生会话名", "Rename in Codex"],
  "session.archive": ["原生归档", "Archive in Codex"],
  "session.restore": ["恢复归档", "Restore in Codex"],
};
const label = (zh: boolean, x: string) => actions[x]?.[zh ? 0 : 1] ?? x;

export type Review = {
  token: string;
  recipient: string;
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
          "另建专用口令，指定接收设备和资源。旧口令和临时口令不含 Vibe。",
          "Create a dedicated passcode for one recipient. Existing and temporary passcodes exclude Vibe.",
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
                "仅批准本次 Claude SDK 模型枚举？",
                "Allow this one Claude SDK model query?",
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
            : t(zh, "授权读取 Claude 模型", "Authorize Claude model query")}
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
function Pick({
  zh,
  value,
  change,
  parent,
}: {
  zh: boolean;
  value: Scope;
  change: (s: Scope) => void;
  parent?: Item;
}) {
  const [items, set] = useState<Item[]>([]),
    [more, next] = useState(false),
    [error, fail] = useState(false);
  const [offset, step] = useState(0);
  useEffect(() => {
    let alive = true;
    call<Page>("vibeHistory", {
      tool: value.toolId,
      project: parent?.key,
      offset,
    }).then(
      (p) => {
        if (!alive) return;
        set((prev) => [
          ...(offset ? prev : []),
          ...p.items.map((v) => ({ ...v, offset })),
        ]);
        next(!!p.more);
      },
      () => {
        if (alive) fail(true);
      },
    );
    return () => {
      alive = false;
    };
  }, [offset, parent?.key, value.toolId]);
  return (
    <div className="vb-tree">
      {items.map((x) => {
        const list = parent?.sessions ?? (parent ? [] : value.projects);
        const key = parent ? "id" : "key";
        const selected = list.find((y) => y[key] === x[key]);
        return (
          <div key={x[key]}>
            <label>
              <input
                type="checkbox"
                checked={!!selected}
                onChange={(e) => {
                  const result = e.target.checked
                    ? [...list, x]
                    : list.filter((y) => y[key] !== x[key]);
                  change({
                    ...value,
                    projects: parent
                      ? value.projects.map((p) =>
                          p.key === parent.key ? { ...p, sessions: result } : p,
                        )
                      : result,
                  });
                }}
              />
              {parent ? x.title || x.id : x.path}
            </label>
            {selected &&
              !parent &&
              (value.actions.includes("continue") ||
                value.actions.includes("history") ||
                value.management?.some((op) => op.startsWith("session."))) && (
                <details>
                  <summary>
                    {t(zh, "另选已有会话", "Select existing sessions")} ·{" "}
                    {selected.sessions?.length ?? 0}
                  </summary>
                  <Pick
                    zh={zh}
                    value={value}
                    change={change}
                    parent={selected}
                  />
                </details>
              )}
          </div>
        );
      })}
      {error && <small>{t(zh, "读取失败", "Read failed")}</small>}
      {!error && !items.length && (
        <small>{t(zh, "暂无记录", "No records")}</small>
      )}
      {more && (
        <button
          type="button"
          onClick={() => {
            next(false);
            step(offset + 5);
          }}
        >
          {t(zh, "再加载 5 项", "Load 5 more")}
        </button>
      )}
    </div>
  );
}
export function VibeEditor({
  value,
  change,
  zh,
}: {
  value: Scope;
  change: (s: Scope) => void;
  zh: boolean;
}) {
  const all = [{ ...value, extra: undefined }, ...(value.extra ?? [])].filter(
    (s) => ["codex", "claude", "antigravity"].includes(s.toolId ?? ""),
  );
  if (!all.length) all.push({ ...blank(), recipient: value.recipient });
  const update = (resources: Scope[]) =>
    change({
      ...resources[0],
      recipient: value.recipient,
      extra: resources.slice(1),
    });
  const names: Record<string, string> = {
    codex: "Codex · App Server",
    claude: "Claude Code · Agent SDK",
    antigravity: "Antigravity · ACP",
  };
  return (
    <div className="vb-editor">
      <label>
        {t(zh, "接收设备 ID", "Recipient device ID")}
        <input
          required
          pattern="[0-9]{9}"
          value={value.recipient}
          onChange={(e) =>
            change({ ...value, recipient: e.target.value.replace(/\s/g, "") })
          }
        />
      </label>
      <div className="nvrow">
        {Object.entries(names).map(([id, name]) => (
          <label key={id}>
            <input
              type="checkbox"
              checked={all.some((s) => s.toolId === id)}
              disabled={all.length === 1 && all[0].toolId === id}
              onChange={(e) =>
                update(
                  e.target.checked
                    ? [
                        ...all,
                        {
                          ...blank(),
                          toolId: id,
                          actions:
                            id === "antigravity"
                              ? ["titles"]
                              : id === "claude"
                                ? [...blank().actions, "approval"]
                                : blank().actions,
                        },
                      ]
                    : all.filter((s) => s.toolId !== id),
                )
              }
            />
            {name}
          </label>
        ))}
      </div>
      {all.map((value, i) => (
        <details key={value.toolId} open>
          <summary>
            {names[value.toolId!]} · {value.models.length}{" "}
            {t(zh, "模型", "models")} · {value.projects.length}{" "}
            {t(zh, "项目", "projects")}
          </summary>
          <ResourceEditor
            value={value}
            zh={zh}
            change={(next) => update(all.map((s, j) => (i === j ? next : s)))}
          />
        </details>
      ))}
    </div>
  );
}
function ResourceEditor({
  value,
  zh,
  change,
}: {
  value: Scope;
  zh: boolean;
  change: (s: Scope) => void;
}) {
  return (
    <div>
      <Models zh={zh} value={value} change={change} />
      <div className="nvrow">
        {Object.keys(actions)
          .filter((a) =>
            value.toolId === "antigravity"
              ? ["titles", "path"].includes(a)
              : value.toolId !== "claude" || a !== "history",
          )
          .map((a) => (
            <label key={a}>
              <input
                type="checkbox"
                disabled={a === "approval" && value.toolId === "claude"}
                checked={
                  value.actions.includes(a) ||
                  (a === "approval" && value.toolId === "claude")
                }
                onChange={(e) =>
                  change({
                    ...value,
                    actions: e.target.checked
                      ? [...value.actions, a]
                      : value.actions.filter((x) => x !== a),
                  })
                }
              />
              {label(zh, a)}
            </label>
          ))}
      </div>
      <p>
        {value.toolId === "antigravity"
          ? t(
              zh,
              "仅共享目录，未启用推理。",
              "Catalog only. Inference disabled.",
            )
          : value.toolId === "claude"
            ? t(
                zh,
                "勾选续聊会保存 Claude 会话，回复可能包含已有上下文。检测到插件时拒绝回传。",
                "Continuations save history and may reveal past context. Plugins block output.",
              )
            : t(
                zh,
                "续聊可能通过回复透露上下文。只勾选愿意共享的会话。续聊仅限文本，禁止写入和执行。",
                "Replies may reveal prior context. Select sessions individually. Text-only continuations. No writing or execution.",
              )}
      </p>
      {value.toolId === "codex" && (
        <details className="vb-management" open={!!value.management?.length || undefined}>
          <summary>{t(zh,"项目与会话管理","Project and session management")} · {value.management?.length ?? 0}</summary>
          <p>{t(zh,"默认关闭。改名、归档和恢复会影响本机 Codex。管理会话需授权标题，恢复后需重新选择共享。不会删除文件或对话。","Off by default. Renaming, archiving and restoring affect local Codex. Session management requires titles. Re-share restored conversations explicitly. Files and conversations are never deleted.")}</p>
          <div className="nvrow">
            {Object.entries(management).map(([op, labels]) => {
              const rights=value.management ?? [];
              return <label key={op}>
                <input type="checkbox" checked={rights.includes(op)}
                  onChange={e=>change({...value,
                    management:e.target.checked?[...rights,op]:rights.filter(x=>x!==op),
                    registrationPaths:op==="project.register"&&!e.target.checked?[]:value.registrationPaths,
                  })}/>
                {labels[zh?0:1]}
              </label>;
            })}
          </div>
          {value.management?.includes("project.register") && <div>
            <p>{t(zh,"输入本机已有目录的完整路径，每行一个。保存后 30 分钟内可注册，注册后沿用本工具的权限。不包含已有会话。","Enter existing local folders, one absolute path per line. Registration expires in 30 minutes. Registered folders use this tool’s permissions and exclude existing sessions.")}</p>
            <textarea rows={3} aria-label={t(zh,"待注册目录","Approved folders")} value={(value.registrationPaths??[]).join("\n")}
              onChange={e=>change({...value,registrationPaths:e.target.value.split("\n")})}/>
          </div>}
        </details>
      )}
      <strong>{t(zh, "授权项目", "Authorized projects")}</strong>
      <Pick key={value.toolId} zh={zh} value={value} change={change} />
    </div>
  );
}
export function useCatalog(self: string, enabled: boolean, version: string) {
  const [data, set] = useState<Device[]>([]);
  useEffect(() => {
    let alive = true;
    let timer: number;
    set([]);
    if (!self || !enabled) return;
    const refresh = async () => {
      try {
        const result = await call<{ devices: Device[] }>("vibeCatalog");
        if (alive) set(result.devices);
      } catch {
        if (alive) set([]);
      } finally {
        if (alive) timer = window.setTimeout(refresh, 10000);
      }
    };
    void refresh();
    return () => {
      alive = false;
      clearTimeout(timer);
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
