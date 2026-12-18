import { useEffect, useRef, useState, type ReactNode } from "react";
import { useLang } from "../lib/i18n";
import {
  IconPencil,
  IconMonitor,
  IconSearch,
  IconCopy,
  IconClose,
  IconPlus,
  IconGrid,
  IconCheck,
} from "./Icons";
import windows from "../assets/devices/windows.webp";
import macos from "../assets/devices/macos.webp";
import "./gallery.css";

export type Device = {
  id: string;
  name: string;
  last_seen: number;
  platform?: string;
  mine?: number;
};
export type Share = { grantId: number; device: string; name: string };
const formatId = (s: string) => s.replace(/(\d{3})(?=\d)/g, "$1 ");
export function DeviceArt({ platform }: { platform?: string }) {
  const src =
    platform === "windows" ? windows : platform === "macos" ? macos : null;
  return (
    <div className="artwork">
      {src ? (
        <img
          src={src}
          draggable={false}
          alt={platform === "windows" ? "Windows" : "macOS"}
        />
      ) : (
        <IconMonitor size={72} strokeWidth={1.1} />
      )}
    </div>
  );
}
export function Panel({
  title,
  children,
  close,
  busy,
}: {
  title: string;
  children: ReactNode;
  close: () => void;
  busy: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const zh = useLang() === "zh";
  useEffect(() => {
    const d = ref.current!;
    d.showModal();
    return () => d.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className="nv-panel"
      aria-label={title}
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) close();
      }}
    >
      <header>
        <h3>{title}</h3>
        <button
          type="button"
          disabled={busy}
          aria-label={zh ? "关闭" : "Close"}
          onClick={close}
        >
          <IconClose />
        </button>
      </header>
      {children}
    </dialog>
  );
}
export function CopyButton({ value, label }: { value: string; label: string }) {
  const [copied, set] = useState(false);
  useEffect(() => {
    if (copied) {
      const id = setTimeout(() => set(false), 1500);
      return () => clearTimeout(id);
    }
  }, [copied]);
  return (
    <button
      className="icon-only"
      type="button"
      title={label}
      aria-label={label}
      onClick={() =>
        void navigator.clipboard.writeText(value).then(
          () => set(true),
          () => set(false),
        )
      }
    >
      {copied ? <IconCheck /> : <IconCopy size={16} />}
    </button>
  );
}
export function DeviceGallery({
  devices,
  self,
  code,
  shares,
  busy,
  onOpen,
  onShare,
}: {
  devices: Device[];
  self: string;
  code?: string;
  shares: Share[];
  busy: boolean;
  onOpen: (id: string, mapping: boolean) => void;
  onShare: (
    op: "share" | "unshare" | "rename",
    data: object,
  ) => Promise<unknown>;
}) {
  const zh = useLang() === "zh";
  const [group, filter] = useState(0),
    [query, input] = useState(""),
    [err, error] = useState("");
  const [compact, layout] = useState(
    () => localStorage.getItem("nv.cards") === "list",
  );
  const [manage, dialog] = useState(false),
    [device, pick] = useState(self),
    [target, setTarget] = useState(""),
    [feedback, notice] = useState(""),
    [saving, save] = useState(false);
  const [editing, edit] = useState<Device | null>(null);
  const [name, change] = useState("");
  const aliasKey = "nv.alias." + self;
  const [aliases, setAliases] = useState<Record<string, string>>(() => {
    try {
      return JSON.parse(localStorage.getItem(aliasKey) || "{}") ?? {};
    } catch {
      return {};
    }
  });
  function pencil(d: Device) {
    const label =
      d.mine === 1
        ? zh
          ? "修改设备名称"
          : "Rename device"
        : zh
          ? "设置本机备注"
          : "Local nickname";
    return (
      <button
        className="icon-only"
        title={label}
        aria-label={label}
        onClick={() => {
          edit(d);
          change(d.name);
          notice("");
        }}
      >
        <IconPencil size={16} />
      </button>
    );
  }
  const peers = devices
    .map((d) =>
      d.mine !== 1 && aliases[d.id] ? { ...d, name: aliases[d.id] } : d,
    )
    .filter((x) => x.id !== self);
  const own = devices.filter((d) => d.mine === 1);
  const list = peers.filter((d) => !group || d.mine === (group === 1 ? 1 : 0));
  const shown = list.filter(
    (d) =>
      d.name.toLowerCase().includes(query.toLowerCase().trim()) ||
      d.id.includes(query.replace(/\s/g, "")),
  );
  const tabs = zh
    ? ["全部设备", "我的电脑", "共享给我"]
    : ["All devices", "My computers", "Shared with me"];
  const connect = zh ? "连接" : "Connect";
  const share = zh ? "共享设备" : "Share device";
  const copy = zh ? "复制设备 ID" : "Copy device ID";
  async function update(op: "share" | "unshare" | "rename", data: object) {
    save(true);
    notice("");
    try {
      await onShare(op, data);
      setTarget("");
      notice(zh ? "已更新共享设置" : "Sharing updated");
    } catch {
      notice(
        zh
          ? "未能更新，请检查分享码或重复授权。"
          : "Could not update. Check the code or existing shares.",
      );
    } finally {
      save(false);
    }
  }
  return (
    <div className="gallery">
      {editing && (
        <Panel
          title={
            editing.mine === 1
              ? zh
                ? "修改设备名称"
                : "Rename device"
              : zh
                ? "仅修改本机备注"
                : "Local nickname only"
          }
          close={() => edit(null)}
          busy={saving}
        >
          <form
            className="nvrow"
            onSubmit={async (e) => {
              e.preventDefault();
              if (saving || !name.trim()) return;
              save(true);
              try {
                if (editing.mine === 1)
                  await onShare("rename", {
                    device: editing.id,
                    name: name.trim(),
                  });
                else {
                  const next = { ...aliases, [editing.id]: name.trim() };
                  localStorage.setItem(aliasKey, JSON.stringify(next));
                  setAliases(next);
                }
                edit(null);
              } catch {
                notice(zh ? "保存失败，请重试" : "Unable to save");
              } finally {
                save(false);
              }
            }}
          >
            <input
              autoFocus
              aria-label={zh ? "设备名称" : "Device name"}
              value={name}
              maxLength={48}
              onChange={(e) => change(e.target.value)}
            />
            <button className="primary" disabled={saving || !name.trim()}>
              {zh ? "保存" : "Save"}
            </button>
          </form>
          {feedback && <p role="alert">{feedback}</p>}
        </Panel>
      )}
      <header>
        <h2>{zh ? "我的设备" : "My devices"}</h2>
        <form
          className="quick"
          onSubmit={(e) => {
            e.preventDefault();
            const id = query.replace(/\s/g, "");
            if (!/^\d{9}$/.test(id) || id === self) {
              error(
                zh
                  ? "请输入其他电脑的 9 位 ID"
                  : "Enter another computer’s 9-digit ID",
              );
              return;
            }
            onOpen(id, false);
          }}
        >
          <IconSearch />
          <input
            aria-label={zh ? "搜索或输入 ID" : "Find a device"}
            value={query}
            placeholder={
              zh ? "搜索名称或输入 9 位设备 ID" : "Name or 9-digit ID"
            }
            onChange={(e) => {
              input(e.target.value);
              error("");
            }}
          />
          <button className="primary" disabled={busy}>
            {zh ? "快速连接" : "Quick connect"}
          </button>
        </form>
      </header>
      {err && <p role="alert">{err}</p>}
      <div className="gallery-tabs">
        {tabs.slice(0, code ? 3 : 1).map((title, i) => (
          <button key={i} aria-pressed={group === i} onClick={() => filter(i)}>
            {title}{" "}
            <b>
              {i === 0
                ? peers.length
                : peers.filter((d) => d.mine === (i === 1 ? 1 : 0)).length}
            </b>
          </button>
        ))}
        <i />
        {own
          .filter((d) => d.id === self)
          .map((d) => (
            <div key={d.id} title={d.name}>
              {pencil(d)}
            </div>
          ))}
        {code && (
          <button
            className="share"
            onClick={() => {
              notice("");
              dialog(true);
            }}
          >
            <IconPlus size={16} />
            {share}
          </button>
        )}
        <button
          title={zh ? "切换视图" : "Switch view"}
          aria-label={zh ? "切换视图" : "Switch view"}
          onClick={() => {
            layout(!compact);
            localStorage.setItem("nv.cards", compact ? "grid" : "list");
          }}
        >
          {compact ? (
            <IconGrid />
          ) : (
            <svg width="18" height="18" stroke="currentColor" strokeWidth="1.5">
              <path d="M1 4h2m2 0h12M1 9h2m2 0h12M1 14h2m2 0h12" />
            </svg>
          )}
        </button>
      </div>
      <div className={compact ? "devices-grid compact" : "devices-grid"}>
        {shown.map((d) => {
          const online = Date.now() / 1000 - d.last_seen < 15;
          return (
            <section
              key={d.id}
              className={"device-tile" + (online ? "" : " offline")}
            >
              <div className="tile-top">
                <span>
                  {online ? (zh ? "在线" : "Online") : zh ? "离线" : "Offline"}
                </span>
                <div className="nvrow">
                  {pencil(d)}
                  <CopyButton label={copy} value={d.id} />
                </div>
              </div>
              <DeviceArt platform={d.platform} />
              <div className="tile-label">
                <strong title={d.name}>{d.name}</strong>
                <small>{formatId(d.id)}</small>
              </div>
              <div className="tile-actions">
                <button
                  disabled={busy || !online}
                  className="primary"
                  onClick={() => onOpen(d.id, false)}
                >
                  {online ? connect : zh ? "离线" : "Offline"}
                </button>
                <button
                  disabled={busy}
                  className="icon-only"
                  aria-label={zh ? "端口映射" : "Port mapping"}
                  title={zh ? "端口映射" : "Port mapping"}
                  onClick={() => onOpen(d.id, true)}
                >
                  <Swap />
                </button>
              </div>
            </section>
          );
        })}
      </div>
      {!shown.length && (
        <section className="tile-empty">
          {zh
            ? "暂无匹配设备，可输入完整 ID 快速连接。"
            : "No matches. Enter a full ID to connect."}
        </section>
      )}
      {manage && code && (
        <Panel title={share} close={() => dialog(false)} busy={saving}>
          <p>{zh ? "我的账号分享码" : "My account sharing code"}</p>
          <div className="nvrow">
            <code style={{ userSelect: "text" }}>{code}</code>
            <CopyButton value={code} label={zh ? "复制分享码" : "Copy code"} />
          </div>
          <p>
            {zh
              ? "对方账号下的电脑将看到所选设备。连接仍需口令。"
              : "All computers on the recipient account will see this device. A password is still required."}
          </p>
          <form
            className="nvrow"
            onSubmit={(e) => {
              e.preventDefault();
              void update("share", { device, code: target.trim() });
            }}
          >
            <select value={device} onChange={(e) => pick(e.target.value)}>
              {own.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name} · {formatId(d.id)}
                </option>
              ))}
            </select>
            <input
              required
              value={target}
              placeholder={zh ? "对方的账号分享码" : "Recipient code"}
              onChange={(e) => setTarget(e.target.value)}
            />
            <button className="primary" disabled={saving || !target.trim()}>
              {zh ? "确认共享" : "Confirm share"}
            </button>
          </form>
          {feedback && <p role="status">{feedback}</p>}
          {shares.map((g) => (
            <div key={g.grantId} className="nvrow line">
              {formatId(g.device)} → {g.name}
              <button
                disabled={saving}
                onClick={() =>
                  void update("unshare", {
                    device: g.device,
                    grantId: g.grantId,
                  })
                }
              >
                {zh ? "撤销" : "Revoke"}
              </button>
            </div>
          ))}
        </Panel>
      )}
    </div>
  );
}
export function Swap() {
  return (
    <svg
      width="19"
      height="19"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M3 7h17l-4-4M21 17H4l4 4" />
    </svg>
  );
}
