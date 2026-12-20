import { names, type Access } from "./Sharing";
import { IconTerminal, IconDownload } from "./Icons";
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
  stats,
  devices,
  self,
  access,
  onAction,
  busy,
  onOpen,
  onShare,
}: {
  stats?: (id: string) => ReactNode;
  devices: Device[];
  self: string;
  access: Access;
  onAction: (id: string, k: string, route: string) => void;
  busy: boolean;
  onOpen: (id: string, mapping: boolean) => void;
  onShare: (op: string, data: object) => Promise<unknown>;
}) {
  const zh = useLang() === "zh";
  const [group, filter] = useState(0),
    [query, input] = useState(""),
    [err, error] = useState("");
  const [compact, layout] = useState(
    () => localStorage.getItem("nv.cards") === "list",
  );
  const [password, pass] = useState(""),
    [del, remove] = useState(false),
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
  const [routes, update] = useState<Record<string, string>>({});
  function route(id: string) {
    return (
      routes[id] ??
      (localStorage.getItem("nv.link." + self + "." + id) === "relay"
        ? "relay"
        : "direct")
    );
  }
  function begin(d: Device) {
    remove(false);
    edit(d);
    change(d.name);
    setTarget(d.id);
    pass("");
    notice("");
  }
  function pencil(d: Device) {
    const label = zh ? "编辑设备" : "Edit device";
    return (
      <button
        className="icon-only"
        title={label}
        aria-label={label}
        onClick={() => {
          begin(d);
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
    ;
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
  const share = zh ? "添加共享设备" : "Add shared device";
  const labels = names(zh);
  async function run(fn: () => Promise<void>) {
    save(true);
    notice("");
    try {
      await fn();
    } catch (e) {
      notice(String(e));
    } finally {
      save(false);
    }
  }
  const copy = zh ? "复制设备 ID" : "Copy device ID";
  return (
    <div className="gallery">
      {editing && (
        <Panel
          busy={saving}
          close={() => {
            pass("");
            edit(null);
          }}
          title={!editing.id ? share : zh ? "编辑设备" : "Edit device"}
        >
          <form
            className="nv-fields"
            onSubmit={(e) => {
              e.preventDefault();
              void run(async () => {
                const changed = target !== editing.id;
                if (target !== self && (password || changed))
                  await onShare("access.pair", { target, password });
                if (
                  editing.mine === 1 &&
                  !changed &&
                  name.trim() !== editing.name
                )
                  await onShare("rename", {
                    device: target,
                    name: name.trim(),
                  });
                else if (!editing.mine || changed) {
                  const next = { ...aliases, [target]: name.trim() };
                  localStorage.setItem(aliasKey, JSON.stringify(next));
                  setAliases(next);
                }
                if (changed && editing.id && !editing.mine)
                  await onShare("access.remove", { target: editing.id });
                pass("");
                edit(null);
                filter(0);
                input("");
              });
            }}
          >
            <label>
              {zh ? "设备 ID" : "Device ID"}
              <input
                required
                readOnly={editing.id === self}
                pattern="[0-9]{9}"
                value={target}
                onChange={(e) =>
                  setTarget(e.target.value.replace(/\D/g, "").slice(0, 9))
                }
              />
            </label>
            {editing.id && editing.id !== target && (
              <small>
                {zh
                  ? "验证成功后改连新设备。原设备的真实 ID 不变。"
                  : "The new device must verify first. Device identities stay unchanged."}
              </small>
            )}
            <label>
              {editing.mine && target === editing.id
                ? zh
                  ? "设备名称"
                  : "Device name"
                : zh
                  ? "本机别名"
                  : "Local alias"}
              <input
                maxLength={40}
                required={!!editing.mine}
                value={name}
                onChange={(e) => change(e.target.value)}
              />
            </label>
            {editing.id !== self && editing.mine!==1 && (
              <>
                <label>
                  {zh ? "对端口令" : "Peer passcode"}
                  <input
                    type="password"
                    autoComplete="new-password"
                    required={!editing.id || target !== editing.id}
                    maxLength={128}
                    value={password}
                    placeholder={
                      zh
                        ? "输入新口令以验证并保存"
                        : "Enter a passcode to verify and save"
                    }
                    onChange={(e) => pass(e.target.value)}
                  />
                </label>
                {editing.id === target && access[target]?.legacy && (
                  <button
                    type="button"
                    disabled={saving}
                    onClick={() =>
                      void run(async () => {
                        await onShare("access.forget", { target });
                      })
                    }
                  >
                    {zh
                      ? "忘记旧版口令及恢复规则"
                      : "Forget legacy passcodes and resume rules"}
                  </button>
                )}
                {editing.id === target &&
                  access[target]?.grants.map((g) => (
                    <div className="nvrow" key={g.id}>
                      <small>
                        {g.caps.map((k) => labels[k]).join(" · ")}{" "}
                        {g.caps.includes("mapping") && g.ports}
                      </small>
                      <button
                        type="button"
                        disabled={saving}
                        onClick={() =>
                          void run(async () => {
                            await onShare("access.forget", {
                              target,
                              id: g.id,
                            });
                          })
                        }
                      >
                        {zh ? "忘记口令" : "Forget"}
                      </button>
                    </div>
                  ))}
              </>
            )}
            <div className="nvrow">
              <button
                className="primary"
                disabled={saving || (target === self && editing.id !== self)}
              >
                {saving
                  ? zh
                    ? "验证中…"
                    : "Verifying…"
                  : zh
                    ? "保存"
                    : "Save"}
              </button>
              {editing.id && !editing.mine && (
                <button
                  type="button"
                  disabled={saving}
                  onClick={() =>
                    del
                      ? void run(async () => {
                          await onShare("access.remove", {
                            target: editing.id,
                          });
                          pass("");
                          edit(null);
                        })
                      : remove(true)
                  }
                >
                  {del
                    ? zh
                      ? "确认从账号移除"
                      : "Confirm removal for account"
                    : zh
                      ? "移除设备"
                      : "Remove device"}
                </button>
              )}
            </div>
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
        {tabs.map((title, i) => (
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
        <button
          className="share"
          onClick={() => begin({ id: "", name: "", last_seen: 0 })}
        >
          <IconPlus size={16} />
          {share}
        </button>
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
          const caps = access[d.id]?.caps ?? [];
          const link = route(d.id);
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
                {d.id===self?<small>{zh?"本机":"This device"}</small>:<select
                  className="link-choice"
                  aria-label={zh ? "连接线路" : "Connection route"}
                  value={link}
                  onChange={(e) => {
                    localStorage.setItem(
                      "nv.link." + self + "." + d.id,
                      e.target.value,
                    );
                    update({ ...routes, [d.id]: e.target.value });
                  }}
                >
                  <option value="direct">P2P</option>
                  <option value="relay">{zh ? "高速中继" : "Relay"}</option>
                </select>}
              </div>
              {d.id!==self && <div className="tile-actions">
                {[
                  "desktop",
                  "terminal",
                  !caps.includes("files") && caps.includes("upload")
                    ? "upload"
                    : "files",
                  "mapping",
                ].map((k, i) => {
                  const Icon = [IconMonitor, IconTerminal, IconDownload, Swap][
                    i
                  ];
                  const title = caps.includes(k)
                    ? labels[k]
                    : zh
                      ? "编辑设备以添加有权限的口令"
                      : "Edit device to add a permitted passcode";
                  return (
                    <button
                      key={k}
                      disabled={busy || !online || !caps.includes(k)}
                      title={title}
                      aria-label={labels[k]}
                      onClick={() => onAction(d.id, k, link)}
                    >
                      <Icon size={18} />
                      <small>
                        {
                          (zh
                            ? ["桌面", "SSH", "文件", "映射"]
                            : ["Desk", "SSH", "Files", "Ports"])[i]
                        }
                      </small>
                    </button>
                  );
                })}
              </div>}
              {d.id!==self && stats?.(d.id)}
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
