import Automation from "./Automation";
import { useEffect, useState } from "react";
import {
  DeviceGallery,
  CopyButton,
  Panel,
  Swap,
  type Device,
  type Share,
} from "./DeviceGallery";
import {
  IconMonitor,
  IconHistory,
  IconLink,
  IconDownload,
  IconBolt,
  IconShield,
  IconLogOut,
} from "./Icons";
import { useLang } from "../lib/i18n";
import { invoke } from "@tauri-apps/api/core";
import { openSession, openTerminal, hostAction } from "../lib/actions";
import { store, useStore } from "../lib/store";
import { api } from "../lib/api";
import { presetSettings } from "../lib/presets";
import "./company.css";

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
  enabled: boolean;
  slots: string[];
  connecting: boolean;
  devices?: Device[];
  shareCode?: string;
  shares?: Share[];
  services?: Service[];
  sessions?: Session[];
  local: string[];
  saved: Saved[];
  error: string;
  root: string;
  traffic?: { month: string; device: string; bytes: number }[];
  membership?: { plan: string; until: number; source: string };
  orders?: {
    id: string;
    plan: string;
    state: string;
    amount_fen: number;
    created: number;
  }[];
  plans?: { plan: string; amount_fen: number }[];
};
const cnScopes: Record<string, string> = {
  "": "完整权限（含文件与终端）",
  desk: "仅远程桌面",
  map: "仅端口映射",
  both: "桌面与端口映射",
};
export function ready(server: string) {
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
const navIcons = [
  IconMonitor,
  Swap,
  IconLink,
  IconDownload,
  IconBolt,
  IconShield,
  IconHistory, IconBolt,
];
const cnMenus = [
  "我的设备",
  "端口映射",
  "我的服务",
  "文件管理",
  "会员中心",
  "安全中心",
  "最近连接","AI 授权",
];
const cnKinds: Record<string, string> = {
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

const time = (n: number) =>
  new Date(n * 1000).toLocaleString("zh-CN", { hour12: false });
export function Company() {
  const zh = useLang() === "zh";
  const kinds: Record<string, string> = zh
    ? cnKinds
    : {
        desktop: "Desktop",
        terminal: "Terminal",
        files: "Download",
        upload: "Upload",
        forward: "Remote → Local",
        reverse: "Local → Remote",
      };
  const routeName = (r: string) =>
    r === "direct" ? (zh ? "仅 P2P" : "P2P") : zh ? "高速中继" : "Relay";
  const scopes = zh
    ? cnScopes
    : {
        "": "Full access",
        desk: "Desktop",
        map: "Mappings",
        both: "Desktop and mappings",
      };
  useEffect(()=>{const open=()=>tab(7);window.addEventListener("snv-panel",open);return ()=>window.removeEventListener("snv-panel",open)},[]);
  const menus = zh
    ? cnMenus
    : [
        "My devices",
        "Mappings",
        "My services",
        "File transfer",
        "Membership",
        "Security",
        "Recent","AI access",
      ];
  const [panel, setPanel] = useState(false);
  const [quick, setQuick] = useState(false);
  function openDevice(id: string, mapping: boolean) {
    if (busy) return;
    choose(id);
    password("");
    one(false);
    tip("");
    setKind(mapping ? "forward" : "desktop");
    setQuick(!peers.some((d) => d.id === id));
    setPanel(!mapping);
    tab(mapping ? 1 : 0);
  }
  function closePanel() {
    setPanel(false);
    setQuick(false);
    choose("");
    password("");

    tip("");
  }

  const [s, set] = useState<State>(),
    [page, tab] = useState(0),
    [msg, tip] = useState(""),
    [busy, wait] = useState(false);
  const base = "https://nvibe.skillto.ai";
  const [offer, showOffer] = useState<{
    plan: string;
    amount_fen: number;
    upgrade: boolean;
    expires: number;
    key: string;
  }>();
  const [target, choose] = useState(""),
    [kind, mode] = useState("desktop"),
    [route, path] = useState("direct"),
    [pwd, password] = useState(""),
    [temp, one] = useState(false);
  const [pub, select] = useState(""),
    [port, entry] = useState(18080),
    [remember, auto] = useState(false);
  const [newPass, pass] = useState(""),
    [code, show] = useState(""),
    [fileId, files] = useState(""),
    [dir, cd] = useState("."),
    [local, pick] = useState("");
  const [items, list] = useState<
    { dir: boolean; name: string; size: number }[]
  >([]);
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
  const historyKey = "nv.recent." + s?.id;
  const recent = (): string[] => {
    try {
      const r = JSON.parse(localStorage.getItem(historyKey) || "[]");
      return Array.isArray(r)
        ? r.filter((id) => typeof id === "string" && /^\d{9}$/.test(id))
        : [];
    } catch {
      return [];
    }
  };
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
    if (mapping && target && s?.enabled && !temp)
      void call<{ slot: string } | null>("mappingDesktop", { target, kind })
        .then((v) => {
          if (live && v) setDesktopSlot(v.slot);
        })
        .catch((e) => {
          if (live) tip(String(e));
        });
    chooseSlot("");

    if (!quick && target && s?.enabled && !temp)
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
  }, [target, kind, temp, s?.id, s?.enabled, quick]);
  const reuse =
    !quick && !temp && (useDesktop ? desktopSlot === slot : cached === slot);
  const relay = route === "relay";
  const active = s?.sessions?.filter((x) => !x.ended) ?? [];
  const month = new Date(Date.now() + 8 * 36e5).toISOString().slice(0, 7);
  const volume = s?.traffic?.filter((t) => t.month === month) ?? [];
  const used = volume.reduce((v, t) => v + t.bytes, 0),
    dev = volume
      .filter((t) => t.device === s?.id)
      .reduce((v, t) => v + t.bytes, 0);
  const membership = s?.membership;
  const canStart =
    membership?.plan === "relay" || (!relay && membership?.plan === "direct");
  const title = (p?: string) =>
    p === "relay"
      ? zh
        ? "高速中继"
        : "Relay"
      : p === "direct"
        ? "P2P"
        : zh
          ? "普通用户"
          : "Free";
  const price = (n: number) => "¥" + (n / 100).toFixed(2);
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
    const res = await call<{
      id: string;
      server: string;
      cacheFailed?: boolean;
      code: string;
      pairing: string;
    }>("start", {
      password: useDesktop ? "" : pwd,
      useDesktop,
      quick,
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
        limit: 0,
      },
    });
    password("");
    if (!quick && !temp && !res.cacheFailed) setCached(slot);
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
    try {
      localStorage.setItem(
        historyKey,
        JSON.stringify(
          [target, ...recent().filter((id) => id !== target)].slice(0, 30),
        ),
      );
    } catch {
      /* local history is optional */
    }
    if (!mapping) closePanel();
  }
  function setKind(k: string) {
    mode(k);
    select("");
    auto(false);
    path("direct");
  }
  const connect = (
    <section>
      <h3>
        {mapping
          ? zh
            ? "创建映射"
            : "Create mapping"
          : zh
            ? "建立连接"
            : "Connect"}
      </h3>
      {kind === "reverse" && peer && (
        <p>
          {zh ? "对方入口" : "Remote entry"} · {peer.name} · 127.0.0.1:{port}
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
            <option value="">
              {zh ? "选择已发布服务" : "Select a service"}
            </option>
            {services.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name} · {p.protocol.toUpperCase()} {p.port}
              </option>
            ))}
          </select>
          <span>
            {kind === "forward"
              ? zh
                ? "本机"
                : "Local"
              : zh
                ? "对方"
                : "Remote"}{" "}
            127.0.0.1
          </span>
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
              }}
            />
            {zh ? "使用此设备已验证的桌面口令" : "Use saved desktop password"}
          </label>
        )}
        <input
          disabled={useDesktop}
          placeholder={
            useDesktop
              ? zh
                ? "使用已保存的桌面口令"
                : "Saved desktop password"
              : reuse
                ? zh
                  ? "已保存 · 留空自动使用，输入可更新"
                  : "Saved · Leave blank to reuse"
                : temp
                  ? zh
                    ? "输入一次性口令"
                    : "One-time password"
                  : quick
                    ? zh
                      ? "输入访问口令，本次不保存"
                      : "Password for this session only"
                    : zh
                      ? "输入对端口令，验证成功后保存在本机"
                      : "Password · saved after verification"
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
            {zh ? "忘记口令" : "Forget password"}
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
          {zh ? "临时口令" : "One-time password"}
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
          <option value="direct">P2P</option>
          <option value="relay">{zh ? "高速中继" : "Relay"}</option>
        </select>
        {mapping && !temp && (
          <label>
            <input
              type="checkbox"
              checked={remember}
              onChange={(e) => auto(e.target.checked)}
            />{" "}
            {zh ? "自动恢复" : "Auto-resume"}
          </label>
        )}
        {canStart ? (
          <button
            className="primary"
            disabled={
              busy ||
              (!peer && !quick) ||
              (!pwd && !reuse) ||
              (mapping &&
                (!pub || port < 1 || port > 65535 || !Number.isInteger(port)))
            }
            onClick={() => void act(start)}
          >
            {busy ? "…" : zh ? "开始连接" : "Connect"}
          </button>
        ) : (
          <button
            className="primary"
            onClick={() => {
              closePanel();
              tab(4);
            }}
          >
            {zh ? "查看会员方案" : "View plans"}
          </button>
        )}
      </div>
    </section>
  );
  const rows = (sessions: Session[]) => (
    <section>
      <h3>
        {page === 0
          ? zh
            ? "运行中"
            : "Running"
          : zh
            ? "业务会话"
            : "Sessions"}{" "}
        · {sessions.length}
      </h3>
      {sessions.length === 0 && (
        <p>{zh ? "没有运行中的业务。" : "No active sessions."}</p>
      )}
      {sessions.map((x) => (
        <div className="nvrow line" key={x.id}>
          <b>{kinds[x.kind]}</b>
          <small>
            {fmt(x.src === s?.id ? x.dst : x.src)}{" "}
            {x.entry ? "/ " + x.entry : ""}
          </small>
          <span>{routeName(x.route)}</span>
          <span>{x.route === "relay" ? gb(x.sent + x.received) : "P2P"}</span>
          {x.ended ? (
            <small>已结束 · {time(x.started)}</small>
          ) : (
            <>
              <span>
                {s?.local.includes(x.id)
                  ? zh
                    ? "已连接"
                    : "Connected"
                  : zh
                    ? "协商中"
                    : "Connecting"}
              </span>
              {["files", "upload"].includes(x.kind) && x.src === s?.id && (
                <button
                  onClick={() =>
                    void act(async () => {
                      await browse(x.id, ".");
                      tab(3);
                    })
                  }
                >
                  {zh ? "打开" : "Open"}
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
                {zh ? "停止" : "Stop"}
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
        {[0, 6, 1, 2, 3, 7, 4, 5].map((i) => {
          const m = menus[i];
          const Icon = navIcons[i];
          return (
            <button
              key={m}
              className={page === i ? "nav-item selected" : "nav-item"}
              disabled={!s?.enabled && i !== 5}
              onClick={() => {
                tab(i);
                setKind(i === 1 ? "forward" : "desktop");
                tip("");
              }}
            >
              <Icon />
              {m}
            </button>
          );
        })}
        <div className="nvfooter">
          {s?.enabled && (
            <button className="on" onClick={() => tab(4)}>
              {title(membership?.plan)}{" "}
              {membership?.source === "trial"
                ? zh
                  ? "· 试用"
                  : "· Trial"
                : ""}
            </button>
          )}
          <div className="local-id">
            <div>
              <small>{zh ? "本机 ID" : "This device"}</small>
              {s?.id && (
                <CopyButton
                  value={s.id}
                  label={zh ? "复制本机 ID" : "Copy my ID"}
                />
              )}
            </div>
            <strong>
              {fmt(s?.id ?? "") || (zh ? "未登录" : "Signed out")}
            </strong>
          </div>
          {s?.signed && (
            <button
              className="nav-item"
              onClick={() =>
                void act(async () => {
                  await call("logout");
                  tab(0);
                  showOffer(undefined);
                  show("");
                  password("");
                })
              }
            >
              <IconLogOut />
              {zh ? "退出登录" : "Sign out"}
            </button>
          )}
        </div>
      </aside>
      <article>
        {(!s?.enabled || page !== 0) && (
          <header>
            <h2>{menus[page]}</h2>
            <span>
              {s?.signed
                ? title(membership?.plan)
                : zh
                  ? "尚未登录"
                  : "Signed out"}
            </span>{" "}
          </header>
        )}
        {!panel && (msg || s?.error) && (
          <div className="notice" role="status">
            {msg || s?.error}
          </div>
        )}
        {!s?.signed && page !== 5 ? (
          <section>
            <h3>skillto-n-vibe</h3>
            <p>
              {zh
                ? "此设备可保持登录 210 天。"
                : "Stay signed in on this device for up to 210 days."}
            </p>
            <div className="nvrow">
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
                {busy
                  ? zh
                    ? "等待浏览器授权…"
                    : "Waiting for browser…"
                  : zh
                    ? "通过 skillto.ai 登录"
                    : "Sign in with skillto.ai"}
              </button>
            </div>
          </section>
        ) : page === 7 ? <Automation zh={zh} devices={peers}/> : page === 5 ? (
          <>
            <section>
              <h3>{zh ? "独立访问口令" : "Access passwords"}</h3>
              <p>
                {zh
                  ? "每种权限可设置一个独立口令，至少 12 位。更换或删除会断开连接并撤销映射凭据。"
                  : "Use at least 12 characters. Changing a password disconnects sessions and revokes saved mapping permissions."}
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
                      {v} ·{" "}
                      {s?.slots.includes(k)
                        ? zh
                          ? "已设置"
                          : "Set"
                        : zh
                          ? "未设置"
                          : "Not set"}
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
                    {zh ? "删除口令" : "Delete password"}
                  </button>
                )}
              </div>
              <div className="nvrow">
                <input
                  type="password"
                  placeholder={zh ? "新的独立口令" : "New password"}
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
                  {zh ? "保存口令" : "Save password"}
                </button>
              </div>
            </section>
            <section>
              <h3>{zh ? "一次性临时口令" : "One-time password"}</h3>
              <p>
                {zh
                  ? "10 分钟内有效，成功连接后最多使用 60 分钟。"
                  : "Valid for 10 minutes. Sessions last up to 60 minutes."}
              </p>
              <div className="nvrow">
                <strong>{code || "•••• ••••"}</strong>
                <button
                  onClick={() =>
                    void act(async () =>
                      show((await call<{ code: string }>("temporary")).code),
                    )
                  }
                >
                  {zh ? "生成新口令" : "Generate password"}
                </button>
                <button onClick={() => show("")}>{zh ? "隐藏" : "Hide"}</button>
              </div>
            </section>
            <section>
              <h3>{zh ? "远程终端" : "Terminal"}</h3>
              <p>
                {zh
                  ? "启用后，已获授权的对端可以使用当前登录用户的完整命令行权限。"
                  : "Enabling this gives authorized peers shell access as the current user."}
              </p>
              <button
                onClick={() =>
                  hostAction({
                    cmd: "setRemoteTerminal",
                    on: !host?.remoteTerminal,
                  })
                }
              >
                {host?.remoteTerminal
                  ? zh
                    ? "关闭终端访问"
                    : "Disable terminal"
                  : zh
                    ? "允许终端访问"
                    : "Enable terminal"}
              </button>
            </section>
          </>
        ) : s?.connecting ? (
          <section>
            {zh ? "正在恢复登录与设备状态…" : "Restoring your session…"}
          </section>
        ) : !s?.enabled ? (
          <section>
            {zh
              ? "服务不可用，请检查版本与账号状态"
              : "Check server version and account status"}{" "}
            · {fmt(s?.id ?? "")}
          </section>
        ) : page === 6 ? (
          <section>
            {recent().length === 0 ? (
              <p>{zh ? "暂无最近连接" : "No recent connections"}</p>
            ) : (
              <button
                onClick={() => {
                  localStorage.removeItem(historyKey);
                  tab(0);
                }}
              >
                {zh ? "清空记录" : "Clear history"}
              </button>
            )}
            {recent().map((id) => (
              <div className="nvrow line" key={id}>
                {peers.find((d) => d.id === id)?.name} {fmt(id)}
                <button
                  className="primary"
                  onClick={() => openDevice(id, false)}
                >
                  {zh ? "连接" : "Connect"}
                </button>
              </div>
            ))}
          </section>
        ) : page === 0 ? (
          <>
            <DeviceGallery
              key={s.id}
              devices={s.devices ?? []}
              self={s.id}
              code={s.shareCode}
              shares={s.shares ?? []}
              busy={busy}
              onOpen={openDevice}
              onShare={(op, data) => call(op, data)}
            />
            {panel && (
              <Panel
                busy={busy}
                title={(peer?.name ? peer.name + " · " : "") + fmt(target)}
                close={closePanel}
              >
                {msg && (
                  <div className="notice" role="alert">
                    {msg}
                  </div>
                )}
                {connect}
              </Panel>
            )}
            {active.length > 0 && rows(active)}
          </>
        ) : page <= 2 ? (
          <>
            <section>
              <h3>{zh ? "选择对端设备" : "Select device"}</h3>
              <select
                aria-label="目标电脑"
                value={target}
                onChange={(e) => {
                  choose(e.target.value);
                  select("");
                  password("");
                }}
              >
                <option value="">
                  {zh ? "请选择电脑" : "Choose a computer"}
                </option>
                {peers.map((d) => (
                  <option value={d.id} key={d.id}>
                    {d.name} · {fmt(d.id)} ·{" "}
                    {Date.now() / 1000 - d.last_seen < 15
                      ? zh
                        ? "在线"
                        : "Online"
                      : zh
                        ? "离线"
                        : "Offline"}
                  </option>
                ))}
              </select>
            </section>
            {page === 2 ? (
              <section>
                <h3>
                  {zh
                    ? "向该设备发布本机服务"
                    : "Publish a service to this device"}
                </h3>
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
                  <input
                    name="name"
                    required
                    placeholder={zh ? "服务名称" : "Name"}
                  />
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
                    placeholder={zh ? "端口" : "Port"}
                  />
                  <button disabled={!peer || busy} className="primary">
                    {zh ? "发布" : "Publish"}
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
                        {zh ? "停止共享" : "Stop sharing"}
                      </button>
                    </div>
                  ))}
              </section>
            ) : (
              connect
            )}
            {page === 1 && s.saved.length > 0 && (
              <section>
                <h3>{zh ? "自动恢复规则" : "Auto-resume rules"}</h3>
                {s.saved.map((r) => (
                  <div className="nvrow" key={r.service + r.entry}>
                    {fmt(r.target)} · {r.entry} · {routeName(r.route)}{" "}
                    <button onClick={() => void act(() => call("forget", r))}>
                      {zh ? "取消自动恢复" : "Disable auto-resume"}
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
              <h3>{zh ? "传输目录" : "Transfer folder"}</h3>
              <div className="nvrow">
                {s.root}
                <button onClick={() => void act(() => call("folder"))}>
                  {zh ? "打开文件夹" : "Open folder"}
                </button>
              </div>
              <p>
                {zh
                  ? "请在远程设备页建立文件下载或上传会话。传输仅限双方的专用目录。"
                  : "Start a file session from My devices. Only dedicated transfer folders are accessible."}
              </p>
            </section>
            {rows(active.filter((x) => ["files", "upload"].includes(x.kind)))}
            {file && (
              <section>
                <h3>{dir}</h3>
                <div className="nvrow">
                  <button onClick={() => void act(() => browse(fileId, "."))}>
                    {zh ? "根目录" : "Root"}
                  </button>
                  <button onClick={() => void act(() => browse(fileId, dir))}>
                    {zh ? "刷新" : "Refresh"}
                  </button>
                </div>
                {file.kind === "upload" && (
                  <div className="nvrow">
                    <input
                      value={local}
                      onChange={(e) => pick(e.target.value)}
                      placeholder={
                        zh ? "本机传输目录中的文件名" : "Local file name"
                      }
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
                      {zh ? "上传" : "Upload"}
                    </button>
                  </div>
                )}
                {items.map((it) => (
                  <div className="nvrow line" key={it.name}>
                    {it.name}{" "}
                    <small>
                      {it.dir ? (zh ? "文件夹" : "Folder") : gb(it.size)}
                    </small>
                    {it.dir ? (
                      <button
                        onClick={() =>
                          void act(() => browse(fileId, dir + "/" + it.name))
                        }
                      >
                        {zh ? "进入" : "Open"}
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
                          {zh ? "下载" : "Download"}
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
              <h3>
                {title(membership?.plan)}{" "}
                {membership?.source === "trial"
                  ? zh
                    ? " · 试用"
                    : " · Trial"
                  : ""}
              </h3>
              {membership?.until ? (
                <p>
                  {zh ? "有效至" : "Valid until"} {time(membership.until)}
                </p>
              ) : null}
              <div className="nvrow">
                {s.plans?.map((p) => (
                  <button
                    key={p.plan}
                    disabled={busy}
                    onClick={() =>
                      void act(async () => {
                        showOffer(undefined);
                        showOffer(
                          await call<NonNullable<typeof offer>>("quote", {
                            plan: p.plan,
                          }),
                        );
                      })
                    }
                  >
                    {title(p.plan)} · {price(p.amount_fen)}
                    {zh ? "/月" : "/month"}
                  </button>
                ))}
              </div>
              {offer && (
                <div className="notice">
                  <b>
                    {title(offer.plan)} ·{" "}
                    {offer.upgrade
                      ? zh
                        ? "补差升级"
                        : "Upgrade"
                      : zh
                        ? "购买一个月"
                        : "One month"}{" "}
                    {price(offer.amount_fen)}
                  </b>
                  <p>
                    {zh
                      ? "一次性付款，不自动续费"
                      : "One payment. No auto-renewal."}
                  </p>
                  <button
                    disabled={busy}
                    onClick={() =>
                      void act(async () => {
                        await call("checkout", offer);
                        showOffer(undefined);
                      })
                    }
                  >
                    {zh ? "前往收银台" : "Checkout"}
                  </button>{" "}
                  <button onClick={() => showOffer(undefined)}>
                    {zh ? "取消" : "Cancel"}
                  </button>
                </div>
              )}
            </section>
            <section>
              <h3>{zh ? "我的订单" : "Orders"}</h3>
              {s.orders?.length
                ? s.orders.map((o) => (
                    <div className="nvrow line" key={o.id}>
                      {time(o.created)} · {title(o.plan)} ·{" "}
                      {price(o.amount_fen)} · {o.state} <small>{o.id}</small>
                    </div>
                  ))
                : "—"}
            </section>
            <section>
              <h3>{zh ? "本月中继用量" : "Monthly relay usage"}</h3>
              {zh ? "账号" : "Account"} {gb(used)}　
              {zh ? (zh ? "本机" : "Local") : "This device"} {gb(dev)}
            </section>
            {rows(s.sessions ?? [])}
          </>
        )}
      </article>
    </div>
  );
}
