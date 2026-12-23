import {
  Credentials,
  Mapping,
  describe,
  type Grant,
  type Access,
} from "./Sharing";
import Automation from "./Automation";
import {
  type Review,
  VibePolicy,
  VibeStats,
  VibeDirectory,
  useCatalog,
} from "./Vibe";
import LocalVibe from "./LocalVibe";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  DeviceGallery,
  CopyButton,
  Panel,
  Swap,
  type Device,
} from "./DeviceGallery";
import {
  IconMonitor,
  IconCpu,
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
  policy?: number;
  ownerPolicy?:number;
  vibeVersion?: number;
  vibeApprovals?: Review[];
  vibeIsolation?: { id: string; code: string };
  vibePairs?: { device: string; credential: string }[];
  id: string;
  signed: boolean;
  enabled: boolean;
  credentials?: Grant[];
  access?: Access;
  tempActive?: boolean;
  connecting: boolean;
  offline?: boolean;
  devices?: Device[];
  sessions?: Session[];
  local: string[];
  saved: Saved[];
  error: string;
  root: string;
  traffic?: { month: string; device: string; bytes: number }[];
  account?: { sub: string; name: string };
  membership?: { plan: string; start?: number; until: number; source: string };
  membership_dates?: {
    expires_at: number | null;
    last_expired_at: number | null;
    next_start_at: number | null;
  };
  orders?: {
    id: string;
    plan: string;
    state: string;
    amount_fen: number;
    created: number;
    paid_at?: number | null;
  }[];
  plans?: { plan: string; amount_fen: number }[];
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
  IconHistory,
  IconBolt,
  IconCpu,
];
const cnMenus = [
  "我的设备",
  "端口映射",
  "",
  "文件管理",
  "会员中心",
  "共享本机",
  "最近连接",
  "AI 授权",
  "本地vibe",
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
  const [dismissed, dismissIsolation] = useState("");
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
  useEffect(() => {
    const open = () => tab(7);
    window.addEventListener("snv-panel", open);
    return () => window.removeEventListener("snv-panel", open);
  }, []);
  const menus = zh
    ? cnMenus
    : [
        "My devices",
        "Mappings",
        "",
        "File transfer",
        "Membership",
        "Share this computer",
        "Recent",
        "AI access",
        "Local vibe",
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
  useEffect(() => {
    if (s?.tempActive === false) show("");
  }, [s?.tempActive]);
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
  const [code, show] = useState(""),
    [fileId, files] = useState(""),
    [dir, cd] = useState("."),
    [local, pick] = useState("");
  const [items, list] = useState<
    { dir: boolean; name: string; size: number }[]
  >([]);
  const host = useStore((st) => st.host);
  const statusRequest = useRef(0);
  async function refreshStatus() {
    const request = ++statusRequest.current;
    try {
      const result = await call<State>("status");
      if (request === statusRequest.current) set(result);
    } catch (error) {
      if (request === statusRequest.current) tip(String(error));
    }
  }
  useEffect(() => {
    void refreshStatus();
    const timer = setInterval(refreshStatus, 1500);
    return () => {
      statusRequest.current++;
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
  async function signIn() {
    await call("login", { base });
    localStorage.setItem("snv.base", base);
    await refreshStatus();
  }
  async function signOut() {
    await call("logout");
    await refreshStatus();
    tab(0);
    showOffer(undefined);
    show("");
    password("");
    choose("");
    files("");
    list([]);
    cd(".");
    pick("");
    one(false);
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
  const relay = route === "relay";
  const catalog = useCatalog(
    s?.id ?? "",
    page === 0 && !!s?.signed && !!((s?.ownerPolicy ?? s?.policy ?? 0) & 4096),
    JSON.stringify(s?.vibePairs ?? []),
  );
  const active =
    s?.sessions?.filter((x) => !x.ended && x.kind !== "vibe") ?? [];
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
  const [fullDate, shortDate] = useMemo(() => {
    const locale = zh ? "zh-CN" : "en-GB";
    const timeZone = "Asia/Shanghai";
    return [
      new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "medium", timeZone, hourCycle: "h23" }),
      new Intl.DateTimeFormat(locale, { dateStyle: "short", timeZone }),
    ];
  }, [zh]);
  const date = (value: number, short = false) => (short ? shortDate : fullDate).format(value * 1000);
  const accountStatus = !s?.signed
    ? (zh ? "未登录" : "Signed out")
    : s.offline
      ? (zh ? "离线，正在重连" : "Offline · reconnecting")
      : s.connecting
        ? (zh ? "正在验证账号" : "Verifying account")
        : s.enabled
          ? (zh ? "已登录" : "Signed in")
          : (zh ? "登录受限" : "Sign-in restricted");
  const dates = s?.membership_dates;
  const activeMembership = !!s?.enabled && (membership?.plan === "direct" || membership?.plan === "relay");
  const membershipStatus = !s?.enabled || !membership
    ? (zh ? "会员状态待确认" : "Membership unverified")
    : activeMembership
      ? (zh ? "生效中" : "Active")
      : dates?.next_start_at
        ? (zh ? "待生效" : "Scheduled")
        : dates?.last_expired_at
          ? (zh ? "已到期" : "Expired")
          : dates
            ? (zh ? "未开通" : "No membership")
            : (zh ? "当前无有效会员" : "No active membership");
  const expiresAt = activeMembership ? dates?.expires_at ?? membership?.until : undefined;
  const source = membership?.source === "trial" ? (zh ? "试用" : "Trial")
    : membership?.source === "gift" ? (zh ? "赠送" : "Gift")
      : (zh ? "购买" : "Purchase");
  const orderStates: Record<string, string> = zh
    ? { pending: "待支付", paid: "已支付", cancelled: "已取消", refunded: "已退款" }
    : { pending: "Awaiting payment", paid: "Paid", cancelled: "Cancelled", refunded: "Refunded" };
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
  async function start(selection?: {
    target: string;
    kind: string;
    route: string;
  }) {
    const selected = selection ?? { target, kind, route };
    const once = !selection && temp;
    if (!selection && !once && pwd) {
      const grant = await call<Grant>("access.pair", { target, password: pwd });
      password("");
      if (grant.caps?.includes("vibe") && !grant.caps.includes(selected.kind)) {
        closePanel();
        return;
      }
    }
    const res = await call<{
      id: string;
      server: string;
      cacheFailed?: boolean;
      code: string;
      pairing: string;
    }>("start", {
      autoCredential: !once,
      password: once ? pwd : "",
      quick: once,
      request: {
        ...selected,
        confirm: selected.route === "relay",
        temporary: once,
      },
    });
    password("");
    const { kind: business, route: line, target: dest } = selected;
    if (business === "desktop" || business === "terminal") {
      sessionStorage.setItem("snv.route." + res.server, line);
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
        if (business === "terminal") await openTerminal(res.code, opt);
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
    } else {
      await browse(res.id, ".");
      tab(3);
    }
    try {
      localStorage.setItem(
        historyKey,
        JSON.stringify(
          [dest, ...recent().filter((id) => id !== dest)].slice(0, 30),
        ),
      );
    } catch {
      /* local history is optional */
    }
    if (panel) closePanel();
  }
  function setKind(k: string) {
    mode(k);
    path("direct");
  }
  const connect = (
    <section className="nv-fields">
      <div className="nvrow">
        {["desktop", "terminal", "files", "upload"].map((k) => (
          <button
            className={kind === k ? "primary" : ""}
            key={k}
            onClick={() => mode(k)}
          >
            {kinds[k]}
          </button>
        ))}
      </div>
      <label>
        <input
          type="checkbox"
          checked={temp}
          onChange={(e) => {
            one(e.target.checked);
            password("");
          }}
        />
        {zh ? "使用一次性口令" : "Use one-time passcode"}
      </label>
      <input
        type="password"
        autoComplete="off"
        value={pwd}
        onChange={(e) => password(e.target.value)}
        placeholder={
          temp
            ? zh
              ? "一次性口令"
              : "One-time passcode"
            : zh
              ? "输入口令以添加设备，留空使用已保存口令"
              : "Enter to pair or leave blank to use a saved passcode"
        }
      />
      <div className="nvrow">
        <select value={route} onChange={(e) => path(e.target.value)}>
          <option value="direct">P2P</option>
          <option value="relay">{zh ? "高速中继" : "Relay"}</option>
        </select>
        {canStart ? (
          <button
            className="primary"
            disabled={busy || (!pwd && (temp || quick))}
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
          <b>{x.kind === "vibe" ? "Vibe" : kinds[x.kind]}</b>
          <small>
            {fmt(x.src === s?.id ? x.dst : x.src)}{" "}
            {x.entry ? "/ " + describe(x) : ""}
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
                        r.target === x.dst &&
                        r.kind === x.kind &&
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
        {[0, 6, 1, 3, 8, 7, 4, 5].map((i) => {
          const m = menus[i];
          const Icon = navIcons[i];
          return (
            <button
              key={m}
              className={page === i ? "nav-item selected" : "nav-item"}
              disabled={!s?.enabled && i !== 5 && !(i === 4 && s?.signed)}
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
          {s?.signed && (
            <button className="on nv-account-summary" onClick={() => tab(4)}>
              <span>{accountStatus}{s.account?.name && ` · ${s.account.name}`}</span>
              <small>
                {activeMembership ? `${title(membership?.plan)} · ${membershipStatus}` : membershipStatus}
              </small>
              {expiresAt && <small title={date(expiresAt)}>{zh ? "有效至" : "Until"} {date(expiresAt, true)}</small>}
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
            <button className="nav-item" disabled={busy} onClick={() => void act(signOut)}>
              <IconLogOut />
              {zh ? "退出登录" : "Sign out"}
            </button>
          )}
        </div>
      </aside>
      <article>
        {s?.signed &&
          s.enabled &&
          s.vibeIsolation &&
          dismissed !== s.vibeIsolation.id && (
            <section role="alert" className="vb-review">
              <h3>
                {zh
                  ? "Claude 会话未通过隔离检查"
                  : "Claude session isolation check failed"}
              </h3>
              <p>
                {s.vibeIsolation.code === "CLAUDE_PLUGINS_ACTIVE"
                  ? zh
                    ? "SDK 报告了已加载的插件，已拒绝回传。"
                    : "The SDK reported active plugins. Output was blocked."
                  : zh
                    ? "无法确认工具、MCP 或会话隔离，已拒绝回传。"
                    : "Tool, MCP or session isolation could not be verified. Output was blocked."}
              </p>
              <p>
                {zh
                  ? "请求可能已执行，请勿自动重试。"
                  : "The request may have run. Do not retry automatically."}{" "}
                <code>{s.vibeIsolation.code}</code>
              </p>
              <button
                type="button"
                onClick={() => dismissIsolation(s.vibeIsolation!.id)}
              >
                {zh ? "知道了" : "Dismiss"}
              </button>
            </section>
          )}
        {s?.signed &&
          s?.enabled &&
          s.vibeApprovals?.map((v) => (
            <section key={v.token} className="vb-review">
              <h3>{zh ? "Vibe 任务待批准" : "Vibe task awaiting approval"}</h3>
              <p>
                {fmt(v.recipient)} · {v.kind} · {v.model} ·{" "}
                {v.resuming
                  ? zh
                    ? "续聊"
                    : "Continue"
                  : zh
                    ? "新任务"
                    : "New task"}
              </p>
              <small>{v.cwd}</small>
              {v.kind === "codex-image" && (
                <strong>
                  {zh
                    ? "仅批准本次 Codex 内建生图。使用临时会话，可能消耗套餐额度。"
                    : "One built-in Codex image in a temporary session. This may use plan quota."}
                </strong>
              )}
              <pre
                style={{
                  whiteSpace: "pre-wrap",
                  overflowWrap: "anywhere",
                  maxHeight: 180,
                  overflow: "auto",
                }}
              >
                {v.prompt}
              </pre>
              <div className="nvrow">
                {[false, true].map((allow) => (
                  <button
                    key={String(allow)}
                    disabled={busy}
                    onClick={() =>
                      void act(async () => {
                        await call("vibeDecision", { token: v.token, allow });
                      })
                    }
                  >
                    {allow
                      ? zh
                        ? "仅批准本轮"
                        : "Allow this turn"
                      : zh
                        ? "拒绝"
                        : "Deny"}
                  </button>
                ))}
                <small>
                  {zh ? "90 秒内未确认将拒绝" : "Denied after 90 seconds"}
                </small>
              </div>
            </section>
          ))}
        {(!s?.enabled || (page !== 0 && page !== 8)) && (
          <header>
            <h2>{menus[page]}</h2>
            {page !== 4 && <span>{accountStatus}</span>}
          </header>
        )}
        {!panel && (msg || s?.error) && (
          <div className="notice" role="status">
            {msg || s?.error}
          </div>
        )}
        {!s?.signed ? (
          <section>
            <h3>skillto-n-vibe</h3>
            <p>
              {zh
                ? "每个账号有独立的设备 ID，可保持登录 210 天。"
                : "Each account has its own device ID and stays signed in for up to 210 days."}
            </p>
            <div className="nvrow">
              <button
                disabled={busy || !base.startsWith("https://")}
                className="primary"
                onClick={() => void act(signIn)}
              >
                {busy
                  ? zh
                    ? "等待浏览器授权并完成设备登录…"
                    : "Waiting for browser authorization and device sign-in…"
                  : zh
                    ? "通过 skillto.ai 登录"
                    : "Sign in with skillto.ai"}
              </button>
            </div>
          </section>
        ) : page === 7 ? (
          <Automation zh={zh} devices={peers} />
        ) : page === 5 ? (
          <>
            {s?.signed && (
              <VibePolicy
                zh={zh}
                policy={s.policy ?? 0}
                supported={s.vibeVersion === 1}
              />
            )}
            {s?.signed && <Credentials zh={zh} grants={s.credentials ?? []} />}
            <section>
              <h3>{zh ? "一次性临时口令" : "One-time password"}</h3>
              <p>
                {zh
                  ? "10 分钟内仅限一次成功连接，最长 60 分钟，不会保存。"
                  : "One connection within 10 minutes, up to 60 minutes. Never saved."}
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
        ) : page === 8 ? (
          <LocalVibe zh={zh} />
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
              stats={(id) => (
                <VibeStats zh={zh} d={catalog.find((d) => d.deviceId === id)} />
              )}
              devices={s.devices ?? []}
              self={s.id}
              access={s.access ?? {}}
              onAction={(id, k, line) => {
                if (k === "mapping") {
                  openDevice(id, true);
                  path(line);
                  return;
                }
                if (
                  membership?.plan !== "relay" &&
                  (membership?.plan !== "direct" || line === "relay")
                ) {
                  tab(4);
                  return;
                }
                void act(() => start({ target: id, kind: k, route: line }));
              }}
              busy={busy}
              onOpen={openDevice}
              onShare={(op, data) => call(op, data)}
            />
            <VibeDirectory zh={zh} data={catalog} />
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
        ) : page === 1 ? (
          <>
            <Mapping
              zh={zh}
              peers={peers}
              target={target}
              select={choose}
              initial={route}
              access={s.access ?? {}}
              busy={busy}
              act={act}
            />
            {page === 1 && s.saved.length > 0 && (
              <section>
                <h3>{zh ? "自动恢复规则" : "Auto-resume rules"}</h3>
                {s.saved.map((r) => (
                  <div
                    className="nvrow"
                    key={r.target + r.kind + r.service + r.entry}
                  >
                    {fmt(r.target)} · {describe(r)} · {routeName(r.route)}{" "}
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
            {file &&
              file.kind === "files" &&
              s.access?.[file.dst]?.caps.includes("upload") && (
                <button
                  disabled={busy}
                  onClick={() =>
                    void act(() =>
                      start({
                        target: file.dst,
                        kind: "upload",
                        route: file.route,
                      }),
                    )
                  }
                >
                  {zh ? "切换到上传" : "Switch to upload"}
                </button>
              )}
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
              <h3>{zh ? "账号与会员" : "Account and membership"}</h3>
              <dl className="nv-membership-details">
                {s.enabled && s.account && <>
                  <dt>{zh ? "当前账号" : "Current account"}</dt>
                  <dd>{s.account.name || s.account.sub}{s.account.name && s.account.name !== s.account.sub && <small>{s.account.sub}</small>}</dd>
                </>}
                <dt>{zh ? "账号状态" : "Account status"}</dt><dd>{accountStatus}</dd>
                <dt>{zh ? "会员状态" : "Membership status"}</dt><dd>{membershipStatus}</dd>
                {activeMembership && <>
                  <dt>{zh ? "当前档位" : "Current plan"}</dt><dd>{title(membership?.plan)} · {source}</dd>
                  {!!membership?.start && <><dt>{zh ? "当前周期开始" : "Current period started"}</dt><dd>{date(membership.start)}</dd></>}
                  {!!membership?.until && membership.until !== expiresAt && <><dt>{zh ? "当前周期结束" : "Current period ends"}</dt><dd>{date(membership.until)}</dd></>}
                  {!!expiresAt && <><dt>{zh ? "会员到期" : "Membership expires"}</dt><dd>{date(expiresAt)}</dd></>}
                </>}
                {s.enabled && !activeMembership && !!dates?.last_expired_at && <>
                  <dt>{zh ? "上次到期" : "Last expired"}</dt><dd>{date(dates.last_expired_at)}</dd>
                </>}
                {s.enabled && !!dates?.next_start_at && <>
                  <dt>{zh ? "下段权益开始" : "Next period starts"}</dt><dd>{date(dates.next_start_at)}</dd>
                </>}
              </dl>
              {s.enabled && (activeMembership || dates?.last_expired_at || dates?.next_start_at) ? <p>{zh ? "日期使用北京时间" : "Dates use Beijing time (UTC+8)"}</p> : null}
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
              {s.enabled && offer && (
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
                      {date(o.created)} · {title(o.plan)} ·{" "}
                      {price(o.amount_fen)} · {orderStates[o.state] ?? o.state}
                      {!!o.paid_at && <small>{zh ? "支付时间" : "Paid at"} {date(o.paid_at)}</small>}
                      <small>{o.id}</small>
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
