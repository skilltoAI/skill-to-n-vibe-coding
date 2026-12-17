import { useEffect, useState } from "react";
import { Logo } from "./Logo";
import { invoke } from "@tauri-apps/api/core";
import { openSession, openTerminal, hostAction } from "../lib/actions";
import { store, useStore } from "../lib/store";
import { api } from "../lib/api";
import { presetSettings } from "../lib/presets";
import "./company.css";

type Device = { id: string; name: string; last_seen: number };
type Service = {
  id: string;
  name: string;
  owner: string;
  grantee: string;
  port: number;
  protocol: string;
};
type Saved = {
  kind: string;
  entry: number;
  route: string;
  target: string;
  service: string;
  limit: number;
};
type Session = Saved & {
  id: string;
  src: string;
  dst: string;
  sent: number;
  received: number;
  started: number;
  ended?: number;
};
type State = {
  id: string;
  signed: boolean;
  approved: boolean;
  slots: string[];
  connecting: boolean;
  devices?: Device[];
  services?: Service[];
  sessions?: Session[];
  local: string[];
  saved: Saved[];
  error: string;
  root: string;
  traffic?: { month: string; device: string; bytes: number }[];
  account?: { device_cap: number; user_cap: number; tail: number }[];
};
const scopes: Record<string, string> = {
  "": "完整权限（含文件与终端）",
  desk: "仅远程桌面",
  map: "仅端口映射",
  both: "桌面与端口映射",
};
function ready(server: string) {
  return new Promise<void>((resolve, reject) => {
    const check = () => {
      const r = store.get().servers.find((x) => x.server === server);
      if (r?.status.state === "connected") {
        clearTimeout(timer);
        off();
        resolve();
      }
    };
    const off = store.subscribe(check);
    const timer = setTimeout(() => {
      off();
      reject(
        new Error(
          "口令已通过，但对端桌面通道握手超时，请检查对端桌面服务和网络。",
        ),
      );
    }, 16000);
    check();
  });
}
const menus = [
  "远程设备",
  "端口映射",
  "我的服务",
  "文件管理",
  "流量与积分",
  "本机安全",
];
const kinds: Record<string, string> = {
  desktop: "远程桌面",
  terminal: "远程终端",
  files: "文件下载",
  upload: "文件上传",
  forward: "远程 → 本机",
  reverse: "本机 → 远程",
};
const call = <T,>(op: string, data: unknown = {}) =>
  invoke<T>("company", { op, data });
const gb = (n = 0) =>
  (n / 1e9).toLocaleString("zh-CN", { maximumFractionDigits: 4 }) + " GB";
const fmt = (id: string) => id?.replace(/(\d{3})(?=\d)/g, "$1 ");
const routeName = (r: string) => (r === "direct" ? "仅 P2P" : "高速中继");
const time = (n: number) =>
  new Date(n * 1000).toLocaleString("zh-CN", { hour12: false });
export function Company() {
  const [s, set] = useState<State>(),
    [page, tab] = useState(0),
    [msg, tip] = useState(""),
    [busy, wait] = useState(false);
  const [base, baseSet] = useState(
      localStorage.getItem("snv.base") || "https://nvibe.skillto.ai",
    ),
    [points, balance] = useState<number>();
  const [target, choose] = useState(""),
    [kind, mode] = useState("desktop"),
    [route, path] = useState("direct"),
    [pwd, password] = useState(""),
    [temp, one] = useState(false);
  const [pub, select] = useState(""),
    [port, entry] = useState(18080),
    [remember, auto] = useState(false),
    [cap, limit] = useState(100);
  const [newPass, pass] = useState(""),
    [code, show] = useState(""),
    [fileId, files] = useState(""),
    [dir, cd] = useState("."),
    [local, pick] = useState("");
  const [items, list] = useState<
    { dir: boolean; name: string; size: number }[]
  >([]);
  const [quote, confirm] = useState(false);
  const host = useStore((st) => st.host);
  useEffect(() => {
    let live = true;
    async function refresh() {
      try {
        const r = await call<State>("status");
        if (live) set(r);
      } catch (e) {
        if (live) tip(String(e));
      }
    }
    void refresh();
    const timer = setInterval(refresh, 1500);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, []);
  useEffect(() => {
    if (s?.approved)
      void call<{ points: number }>("balance")
        .then((x) => balance(x.points))
        .catch(() => balance(undefined));
  }, [s?.approved]);
  async function act(fn: () => Promise<unknown>) {
    if (busy) return;
    wait(true);
    tip("");
    try {
      await fn();
    } catch (e) {
      tip(String(e));
    } finally {
      wait(false);
    }
  }
  const peers = s?.devices?.filter((d) => d.id !== s.id) ?? [];
  const peer = peers.find((d) => d.id === target);
  const services =
    s?.services?.filter((p) =>
      kind === "forward"
        ? p.owner === target && p.grantee === s?.id
        : p.owner === s?.id && p.grantee === target,
    ) ?? [];
  const mapping = kind === "forward" || kind === "reverse";
  const [desktopSlot, setDesktopSlot] = useState<string | null>(null);
  const [useDesktop, setUseDesktop] = useState(false);
  const [slot, chooseSlot] = useState(""),
    [own, chooseOwn] = useState("desk"),
    [cached, setCached] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    password("");
    setCached(null);
    setDesktopSlot(null);
    setUseDesktop(false);
    if (mapping && target && s?.approved && !temp)
      void call<{ slot: string } | null>("mappingDesktop", { target, kind })
        .then((v) => {
          if (live && v) setDesktopSlot(v.slot);
        })
        .catch((e) => {
          if (live) tip(String(e));
        });
    chooseSlot("");
    confirm(false);
    if (target && s?.approved && !temp)
      void call<{ slot: string } | null>("peer", { target, kind })
        .then((v) => {
          if (live && v) {
            chooseSlot(v.slot);
            setCached(v.slot);
          }
        })
        .catch((e) => {
          if (live) tip(String(e));
        });
    return () => {
      live = false;
    };
  }, [target, kind, temp, s?.id, s?.approved]);
  const reuse = !temp && (useDesktop ? desktopSlot === slot : cached === slot);
  const relay = route === "relay";
  const active = s?.sessions?.filter((x) => !x.ended) ?? [];
  const month = new Date(Date.now() + 8 * 36e5).toISOString().slice(0, 7);
  const volume = s?.traffic?.filter((t) => t.month === month) ?? [];
  const used = volume.reduce((v, t) => v + t.bytes, 0),
    dev = volume
      .filter((t) => t.device === s?.id)
      .reduce((v, t) => v + t.bytes, 0);
  const account = s?.account?.[0];
  const file = active.find((x) => x.id === fileId);
  async function browse(id: string, p: string) {
    const r = await call<{ files: typeof items }>("file", {
      id,
      request: { op: "list", path: p },
    });
    list(r.files);
    cd(p);
    files(id);
  }
  async function start() {
    confirm(false);
    const res = await call<{
      id: string;
      server: string;
      cacheFailed?: boolean;
      code: string;
      pairing: string;
    }>("start", {
      password: useDesktop ? "" : pwd,
      useDesktop,
      request: {
        target,
        kind,
        route,
        confirm: relay,
        temporary: temp,
        credential: temp ? "" : slot,
        entry: mapping ? port : 0,
        service: mapping ? pub : null,
        remember: mapping && !temp && remember,
        limit: mapping && remember && relay ? cap * 1e8 : 0,
      },
    });
    password("");
    if (!temp && !res.cacheFailed) setCached(slot);
    setUseDesktop(false);
    if (res.cacheFailed) tip("已连接，但系统钥匙串无法保存口令");
    if (kind === "desktop" || kind === "terminal") {
      sessionStorage.setItem("snv.route." + res.server, route);
      const cleanup = () => {
        sessionStorage.removeItem("snv.route." + res.server);
        const st = store.get();
        if (st.selectedServer === res.server)
          store.selectServer(st.servers[0].server);
        void call("stop", { id: res.id }).catch(() => {});
      };
      try {
        const app = await api.appInfo();
        const cfg = await api.serverSettings!.get();
        store.configureServers(app, cfg, res.server);
        store.setRoute("relayOnly");
        await ready(res.server);
        const opt = { server: res.server, pairing: res.pairing };
        if (kind === "terminal") await openTerminal(res.code, opt);
        else await openSession(res.code, presetSettings("smooth", "h264"), opt);
        const active = () =>
          store
            .get()
            .sessions.some(
              (x) => x.server === res.server && x.state !== "closed",
            );
        if (!active())
          throw new Error("桌面或终端未启动，请检查目标电脑授权与系统权限");
        const off = store.subscribe(() => {
          if (!active()) {
            off();
            cleanup();
          }
        });
        store.selectServer(cfg.server);
      } catch (e) {
        cleanup();
        throw e;
      }
    } else if (!mapping) {
      await browse(res.id, ".");
      tab(3);
    } else tip("已建立授权通道，请核对入口端口状态。");
  }
  function setKind(k: string) {
    mode(k);
    select("");
    auto(false);
    path("direct");
    confirm(false);
  }
  const connect = (
    <section>
      <h3>{mapping ? "创建映射" : "建立连接"}</h3>
      {kind === "reverse" && peer && (
        <p>
          使用 {peer.name} 的访问口令。连接成功后，在 {peer.name} 上访问
          127.0.0.1:{port}，即可连接本机发布的服务。
        </p>
      )}
      <div className="nvrow">
        {Object.entries(kinds)
          .filter(([k]) =>
            mapping
              ? ["forward", "reverse"].includes(k)
              : !["forward", "reverse"].includes(k),
          )
          .map(([k, v]) => (
            <button
              key={k}
              className={kind === k ? "on" : ""}
              onClick={() => setKind(k)}
            >
              {v}
            </button>
          ))}
      </div>
      {mapping && (
        <div className="nvrow">
          <select value={pub} onChange={(e) => select(e.target.value)}>
            <option value="">选择已发布服务</option>
            {services.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name} · {p.protocol.toUpperCase()} {p.port}
              </option>
            ))}
          </select>
          <span>{kind === "forward" ? "本机" : "对方"}入口 127.0.0.1</span>
          <input
            type="number"
            min="1"
            max="65535"
            value={port}
            onChange={(e) => entry(+e.target.value)}
          />
        </div>
      )}
      <div className="nvrow">
        {!temp && (
          <select
            aria-label="对端口令权限"
            disabled={useDesktop}
            value={slot}
            onChange={(e) => {
              chooseSlot(e.target.value);
              password("");
              confirm(false);
            }}
          >
            {Object.entries(scopes)
              .filter(
                ([k]) =>
                  !k ||
                  (mapping
                    ? k === "map" || k === "both"
                    : kind === "desktop" && (k === "desk" || k === "both")),
              )
              .map(([k, v]) => (
                <option key={k} value={k}>
                  {v}
                </option>
              ))}
          </select>
        )}
        {mapping && !temp && desktopSlot !== null && (
          <label>
            <input
              type="checkbox"
              checked={useDesktop}
              disabled={busy}
              onChange={(e) => {
                setUseDesktop(e.target.checked);
                chooseSlot(e.target.checked ? desktopSlot : (cached ?? ""));
                password("");
                confirm(false);
              }}
            />
            使用此设备已验证的桌面口令
          </label>
        )}
        <input
          disabled={useDesktop}
          placeholder={
            useDesktop
              ? "使用已保存的桌面口令"
              : reuse
                ? "已保存 · 留空自动使用，输入可更新"
                : temp
                  ? "输入一次性口令"
                  : "输入对端口令，验证成功后保存在本机"
          }
          type="password"
          autoComplete="off"
          value={pwd}
          onChange={(e) => password(e.target.value)}
        />
        {reuse && !useDesktop && (
          <button
            disabled={busy}
            onClick={() =>
              void act(async () => {
                await call("forgetPeer", { target, kind });
                setCached(null);
                password("");
              })
            }
          >
            忘记口令
          </button>
        )}
        <label>
          <input
            type="checkbox"
            checked={temp}
            onChange={(e) => {
              one(e.target.checked);
              auto(false);
            }}
          />{" "}
          临时口令
        </label>
      </div>
      <div className="nvrow">
        <select
          aria-label="线路"
          value={route}
          onChange={(e) => {
            path(e.target.value);
            auto(false);
          }}
        >
          <option value="direct">免费 · 仅 P2P</option>
          <option value="relay">高速中继 · 10 积分/GB</option>
        </select>
        {mapping && !temp && (
          <label>
            <input
              type="checkbox"
              checked={remember}
              onChange={(e) => auto(e.target.checked)}
            />{" "}
            允许自动恢复{relay ? "并扣分" : ""}
          </label>
        )}
        {mapping && remember && relay && (
          <label>
            每月上限{" "}
            <input
              type="number"
              min="1"
              value={cap}
              onChange={(e) => limit(+e.target.value)}
            />{" "}
            积分
          </label>
        )}
        <button
          className="primary"
          disabled={
            busy ||
            !peer ||
            (!pwd && !reuse) ||
            (mapping &&
              (!pub || port < 1 || port > 65535 || !Number.isInteger(port))) ||
            (relay && remember && (!Number.isInteger(cap) || cap < 1))
          }
          onClick={() => (relay ? confirm(true) : void act(start))}
        >
          {busy ? "正在处理…" : relay ? "查看费用" : "开始直连"}
        </button>
      </div>
      {quote && (
        <div className="notice">
          <strong>确认使用高速中继</strong>
          <p>
            {peer?.name} · {kinds[kind]} · 10
            积分/GB。双向合计，由本账号承担。预留最多 10
            积分，未用部分释放。余额 {points ?? "待查询"} 积分。
            {remember
              ? "自动恢复上限 " + cap + " 积分/月。"
              : "本次结束后不自动付费。"}
          </p>
          <button onClick={() => confirm(false)}>取消</button>{" "}
          <button
            className="primary"
            disabled={busy}
            onClick={() => void act(start)}
          >
            确认开启并按量扣分
          </button>
        </div>
      )}
    </section>
  );
  const rows = (sessions: Session[]) => (
    <section>
      <h3>业务会话</h3>
      {sessions.length === 0 && <p>没有运行中的业务。</p>}
      {sessions.map((x) => (
        <div className="nvrow line" key={x.id}>
          <b>{kinds[x.kind]}</b>
          <small>
            {fmt(x.src === s?.id ? x.dst : x.src)}{" "}
            {x.entry ? "/ " + x.entry : ""}
          </small>
          <span>{routeName(x.route)}</span>
          <span>{x.route === "relay" ? gb(x.sent + x.received) : "免费"}</span>
          {x.ended ? (
            <small>已结束 · {time(x.started)}</small>
          ) : (
            <>
              <span>{s?.local.includes(x.id) ? "已连接" : "协商中"}</span>
              {["files", "upload"].includes(x.kind) && x.src === s?.id && (
                <button
                  onClick={() =>
                    void act(async () => {
                      await browse(x.id, ".");
                      tab(3);
                    })
                  }
                >
                  打开
                </button>
              )}
              <button
                onClick={() =>
                  void act(async () => {
                    const m = s?.saved.find(
                      (r) =>
                        r.service === x.service &&
                        r.entry === x.entry &&
                        x.src === s.id,
                    );
                    if (m) await call("forget", m);
                    await call("stop", { id: x.id });
                  })
                }
              >
                停止
              </button>
            </>
          )}
        </div>
      ))}
    </section>
  );
  return (
    <div className="nv">
      <aside>
        <div className="nvbrand">
          <Logo size={36} />
          skillto-n-vibe
        </div>
        {menus.map((m, i) => (
          <button
            key={m}
            className={page === i ? "selected" : ""}
            disabled={!s?.approved && i !== 5}
            onClick={() => {
              tab(i);
              setKind(i === 1 ? "forward" : "desktop");
              tip("");
            }}
          >
            <small>0{i + 1}</small>
            {m}
          </button>
        ))}
        <div className="nvfooter">
          <small>本机 ID</small>
          <strong>{fmt(s?.id ?? "") || "未登录"}</strong>
          {s?.signed && (
            <button
              onClick={() =>
                void act(async () => {
                  await call("logout");
                  tab(0);
                  balance(undefined);
                  show("");
                  password("");
                })
              }
            >
              退出登录
            </button>
          )}
        </div>
      </aside>
      <article>
        <header>
          <h2>{menus[page]}</h2>
          <span>
            {s?.approved
              ? "● 已审批"
              : s?.connecting
                ? "正在连接"
                : s?.signed
                  ? "等待审批"
                  : "尚未登录"}
          </span>
        </header>
        {(msg || s?.error) && (
          <div className="notice" role="status">
            {msg || s?.error}
          </div>
        )}
        {!s?.signed && page !== 5 ? (
          <section>
            <h3>连接企业控制服务</h3>
            <p>首次登录需管理员审批。此设备可保持登录 210 天。</p>
            <div className="nvrow">
              <input
                value={base}
                placeholder="https://企业控制服务地址"
                onChange={(e) => {
                  baseSet(e.target.value);
                  if (e.target.value.startsWith("https://"))
                    localStorage.setItem("snv.base", e.target.value);
                }}
              />
              <button
                disabled={busy || !base.startsWith("https://")}
                className="primary"
                onClick={() =>
                  void act(async () => {
                    await call("login", { base });
                    localStorage.setItem("snv.base", base);
                  })
                }
              >
                {busy ? "等待浏览器授权…" : "通过 skillto.ai 登录"}
              </button>
            </div>
          </section>
        ) : page === 5 ? (
          <>
            <section>
              <h3>独立访问口令</h3>
              <p>
                每种权限可设置一个独立口令，至少 12
                位。连接时选择对应权限。更换或删除会断开连接并撤销映射凭据。
              </p>
              <div className="nvrow">
                <select
                  aria-label="本机口令权限"
                  value={own}
                  onChange={(e) => {
                    chooseOwn(e.target.value);
                    pass("");
                  }}
                >
                  {Object.entries(scopes).map(([k, v]) => (
                    <option key={k} value={k}>
                      {v} · {s?.slots.includes(k) ? "已设置" : "未设置"}
                    </option>
                  ))}
                </select>
                {s?.slots.includes(own) && (
                  <button
                    disabled={busy}
                    onClick={() =>
                      void act(async () => {
                        await call("removePass", { slot: own });
                        pass("");
                        show("");
                        tip("已撤销该口令");
                      })
                    }
                  >
                    删除口令
                  </button>
                )}
              </div>
              <div className="nvrow">
                <input
                  type="password"
                  placeholder="新的独立口令"
                  value={newPass}
                  onChange={(e) => pass(e.target.value)}
                />
                <button
                  onClick={() =>
                    void act(async () => {
                      await call("pass", { password: newPass, slot: own });
                      pass("");
                      show("");
                      tip("已更新");
                    })
                  }
                >
                  保存口令
                </button>
              </div>
            </section>
            <section>
              <h3>一次性临时口令</h3>
              <p>10 分钟内有效，成功连接后最多使用 60 分钟。</p>
              <div className="nvrow">
                <strong>{code || "•••• ••••"}</strong>
                <button
                  onClick={() =>
                    void act(async () =>
                      show((await call<{ code: string }>("temporary")).code),
                    )
                  }
                >
                  生成新口令
                </button>
                <button onClick={() => show("")}>隐藏</button>
              </div>
            </section>
            <section>
              <h3>远程终端</h3>
              <p>
                启用后，已获授权的对端可以使用当前登录用户的完整命令行权限。
              </p>
              <button
                onClick={() =>
                  hostAction({
                    cmd: "setRemoteTerminal",
                    on: !host?.remoteTerminal,
                  })
                }
              >
                {host?.remoteTerminal ? "关闭终端访问" : "允许终端访问"}
              </button>
            </section>
          </>
        ) : s?.connecting ? (
          <section>正在恢复登录与设备状态…</section>
        ) : !s?.approved ? (
          <section>设备 {fmt(s?.id ?? "")} 正在等待管理员审批。</section>
        ) : page <= 2 ? (
          <>
            <section>
              <h3>选择对端设备</h3>
              <select
                aria-label="目标电脑"
                value={target}
                onChange={(e) => {
                  choose(e.target.value);
                  select("");
                  password("");
                  confirm(false);
                }}
              >
                <option value="">请选择电脑</option>
                {peers.map((d) => (
                  <option value={d.id} key={d.id}>
                    {d.name} · {fmt(d.id)} ·{" "}
                    {Date.now() / 1000 - d.last_seen < 15 ? "在线" : "离线"}
                  </option>
                ))}
              </select>
            </section>
            {page === 2 ? (
              <section>
                <h3>向该设备发布本机服务</h3>
                <form
                  className="nvrow"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const data = Object.fromEntries(
                      new FormData(e.currentTarget),
                    );
                    void act(() =>
                      call("publish", {
                        ...data,
                        port: Number(data.port),
                        grantee: target,
                      }),
                    );
                  }}
                >
                  <input name="name" required placeholder="服务名称" />
                  <select name="protocol">
                    <option value="tcp">TCP</option>
                    <option value="udp">UDP</option>
                  </select>
                  <input
                    required
                    name="port"
                    type="number"
                    min="1"
                    max="65535"
                    placeholder="端口"
                  />
                  <button disabled={!peer || busy} className="primary">
                    发布
                  </button>
                </form>
                {s.services
                  ?.filter((p) => p.owner === s.id)
                  .map((p) => (
                    <div key={p.id} className="nvrow line">
                      {p.name} · {p.protocol} 127.0.0.1:{p.port} →{" "}
                      {fmt(p.grantee)}
                      <button
                        onClick={() =>
                          void act(() => call("unpublish", { id: p.id }))
                        }
                      >
                        停止共享
                      </button>
                    </div>
                  ))}
              </section>
            ) : (
              connect
            )}
            {page === 1 && s.saved.length > 0 && (
              <section>
                <h3>自动恢复规则</h3>
                {s.saved.map((r) => (
                  <div className="nvrow" key={r.service + r.entry}>
                    {fmt(r.target)} · {r.entry} · {routeName(r.route)}{" "}
                    <button onClick={() => void act(() => call("forget", r))}>
                      取消自动恢复
                    </button>
                  </div>
                ))}
              </section>
            )}
            {rows(active)}
          </>
        ) : page === 3 ? (
          <>
            <section>
              <h3>传输目录</h3>
              <div className="nvrow">
                {s.root}
                <button onClick={() => void act(() => call("folder"))}>
                  打开文件夹
                </button>
              </div>
              <p>
                请在远程设备页建立文件下载或上传会话。传输仅限双方的专用目录。
              </p>
            </section>
            {rows(active.filter((x) => ["files", "upload"].includes(x.kind)))}
            {file && (
              <section>
                <h3>{dir}</h3>
                <div className="nvrow">
                  <button onClick={() => void act(() => browse(fileId, "."))}>
                    根目录
                  </button>
                  <button onClick={() => void act(() => browse(fileId, dir))}>
                    刷新
                  </button>
                </div>
                {file.kind === "upload" && (
                  <div className="nvrow">
                    <input
                      value={local}
                      onChange={(e) => pick(e.target.value)}
                      placeholder="本机传输目录中的文件名"
                    />
                    <button
                      disabled={busy || !local}
                      onClick={() =>
                        void act(async () => {
                          const r = await call<{ sha256: string }>("file", {
                            id: fileId,
                            request: {
                              op: "upload",
                              path: dir + "/" + local,
                              local,
                            },
                          });
                          tip("已上传 SHA-256 " + r.sha256);
                          await browse(fileId, dir);
                        })
                      }
                    >
                      上传
                    </button>
                  </div>
                )}
                {items.map((it) => (
                  <div className="nvrow line" key={it.name}>
                    {it.name} <small>{it.dir ? "文件夹" : gb(it.size)}</small>
                    {it.dir ? (
                      <button
                        onClick={() =>
                          void act(() => browse(fileId, dir + "/" + it.name))
                        }
                      >
                        进入
                      </button>
                    ) : (
                      file.kind === "files" && (
                        <button
                          disabled={busy}
                          onClick={() =>
                            void act(async () => {
                              const r = await call<{ sha256: string }>("file", {
                                id: fileId,
                                request: {
                                  op: "download",
                                  path: dir + "/" + it.name,
                                  local: it.name,
                                },
                              });
                              tip("已下载 SHA-256 " + r.sha256);
                            })
                          }
                        >
                          下载
                        </button>
                      )
                    )}
                  </div>
                ))}
              </section>
            )}
          </>
        ) : (
          <>
            <section>
              <h3>官网积分 · {points ?? "待查询"}</h3>
              <p>
                每 100 MB 消耗 1 积分，未满部分跨月累计。100 GB 折合人民币 20
                元。
              </p>
              <button
                onClick={() =>
                  void act(async () =>
                    balance((await call<{ points: number }>("balance")).points),
                  )
                }
              >
                更新余额
              </button>
            </section>
            {(
              [
                ["个人", used, account?.user_cap ?? 0],
                ["本机", dev, account?.device_cap ?? 0],
              ] as const
            ).map(([k, n, max]) => (
              <section key={k}>
                <h3>{k}本月中继用量</h3>
                {gb(n)} / {gb(max)} <progress value={n} max={max || 1} />
                {max > 0 && n / max >= 0.8 && (
                  <p>已使用 {Math.floor((n / max) * 100)}% 的额度</p>
                )}
              </section>
            ))}
            {rows(s.sessions ?? [])}
          </>
        )}
      </article>
    </div>
  );
}
