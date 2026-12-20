import { blank, VibeEditor, type Scope } from "./Vibe";
import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Panel, type Device } from "./DeviceGallery";
import { IconCopy, IconEye, IconPencil, IconPlus } from "./Icons";

export type Grant = {
  vibe?: Scope;
  id?: string;
  name?: string;
  enabled: boolean;
  caps: string[];
  ports: string;
  protocols: string[];
};
export type Access = Record<
  string,
  { caps: string[]; grants: Grant[]; legacy?: boolean }
>;
export const request = <T,>(op: string, data: object = {}) =>
  invoke<T>("company", { op, data });
export function names(zh: boolean): Record<string, string> {
  return zh
    ? {
        desktop: "远程桌面",
        terminal: "SSH · 内置终端",
        files: "文件下载",
        upload: "文件上传",
        vibe: "Vibe",
        mapping: "端口映射",
      }
    : {
        desktop: "Desktop",
        terminal: "SSH · Built-in terminal",
        files: "Download",
        upload: "Upload",
        vibe: "Vibe",
        mapping: "Port mapping",
      };
}
export function Credentials({ zh, grants }: { zh: boolean; grants: Grant[] }) {
  const [draft, set] = useState<Grant>(),
    [pass, change] = useState(""),
    [visible, show] = useState(false),
    [busy, lock] = useState(false),
    [msg, note] = useState(""),
    [remove, confirm] = useState<string>();
  const labels = names(zh);
  function edit(g?: Grant) {
    note("");
    change("");
    show(false);
    confirm(undefined);
    set(g);
  }
  async function run(op: string, g: object = {}) {
    lock(true);
    note("");
    try {
      const result = await request<string>("access." + op, g);
      if (op === "generate") {
        change(result);
        show(true);
      }
      if (op === "copy")
        note(
          zh
            ? "邀请信息已复制，请仅发送给信任的人。"
            : "Invitation copied. Send it only to trusted people.",
        );
      if (op === "edit" || op === "delete") edit();
    } catch (e) {
      note(String(e));
    } finally {
      lock(false);
    }
  }
  return (
    <section>
      <div className="nvrow">
        <h3 style={{ flex: 1 }}>{zh ? "访问口令" : "Access passcodes"}</h3>
        <button
          className="primary"
          disabled={busy}
          onClick={() =>
            edit({
              caps: ["desktop"],
              enabled: true,
              ports: "1-65535",
              protocols: ["tcp", "udp"],
            })
          }
        >
          <IconPlus size={15} />
          {zh ? " 新建口令" : " New passcode"}
        </button>
      </div>
      <p>
        {zh
          ? "每个口令单独授权。查看或复制邀请时需要验证本机身份。"
          : "Each passcode has its own permissions. Verify your identity to view or copy an invitation."}
      </p>
      {!draft && msg && <p role="status">{msg}</p>}
      {grants.map((g) => (
        <div className="nvrow line" key={g.id}>
          <div style={{ flex: 1 }}>
            <strong>{g.name}</strong>{" "}
            {!g.enabled && (zh ? "已停用" : "Disabled")}
            <p>
              {g.caps.map((k) => labels[k]).join(" · ")}{" "}
              {g.caps.includes("mapping") &&
                g.protocols.join("/").toUpperCase() + " " + g.ports}
            </p>
          </div>
          <button
            disabled={busy}
            onClick={() => void run("reveal", { id: g.id })}
          >
            <IconEye size={16} /> {zh ? "查看" : "View"}
          </button>
          <button
            disabled={busy || !g.enabled}
            onClick={() => void run("copy", { id: g.id })}
          >
            <IconCopy size={16} /> {zh ? "复制邀请" : "Copy invite"}
          </button>
          <button disabled={busy} onClick={() => edit(g)}>
            <IconPencil size={16} /> {zh ? "编辑" : "Edit"}
          </button>
        </div>
      ))}
      {draft && (
        <Panel
          title={zh ? "配置访问口令" : "Configure passcode"}
          busy={busy}
          close={() => edit()}
        >
          <form
            className="nv-fields"
            onSubmit={(e) => {
              e.preventDefault();
              void run("edit", { ...draft, password: pass || undefined });
            }}
          >
            <label>
              {zh ? "名称" : "Name"}
              <input
                required
                maxLength={40}
                value={draft.name || ""}
                onChange={(e) => set({ ...draft, name: e.target.value })}
              />
            </label>
            <div className="nvrow">
              <input
                required={!draft.id}
                autoComplete="new-password"
                minLength={12}
                maxLength={128}
                type={visible ? "text" : "password"}
                value={pass}
                onChange={(e) => change(e.target.value)}
                placeholder={
                  draft.id
                    ? zh
                      ? "留空保留现有口令"
                      : "Leave empty to keep current"
                    : zh
                      ? "至少 12 位"
                      : "12 characters minimum"
                }
              />
              <button
                type="button"
                disabled={busy}
                title={zh ? "随机生成 12 位" : "Generate 12 characters"}
                onClick={() => void run("generate")}
              >
                <svg
                  width="20"
                  height="20"
                  viewBox="0 0 24 24"
                  stroke="currentColor"
                  fill="none"
                  strokeWidth="1.7"
                >
                  <rect x="2" y="2" width="20" height="20" rx="5" />
                  {[7, 12, 17].map((v) => (
                    <circle key={v} cx={v} cy={v} r="1" fill="currentColor" />
                  ))}
                </svg>
              </button>
              <button
                type="button"
                title={zh ? "显示或隐藏" : "Show or hide"}
                onClick={() => show(!visible)}
              >
                <IconEye />
              </button>
            </div>
            <div className="nvrow">
              {Object.entries(labels).map(([k, label]) => (
                <label key={k}>
                  <input
                    type="checkbox"
                    disabled={
                      !!draft.id &&
                      ((k === "vibe") !== draft.caps.includes("vibe") ||
                        draft.caps.includes("vibe"))
                    }
                    checked={draft.caps.includes(k)}
                    onChange={(e) =>
                      set({
                        ...draft,
                        vibe:
                          k === "vibe" && e.target.checked
                            ? blank()
                            : undefined,
                        caps: e.target.checked
                          ? k === "vibe"
                            ? ["vibe"]
                            : [...draft.caps.filter((c) => c !== "vibe"), k]
                          : draft.caps.filter((c) => c !== k),
                      })
                    }
                  />{" "}
                  {label}
                </label>
              ))}
            </div>
            {draft.caps.includes("vibe") && draft.vibe && (
              <VibeEditor
                value={draft.vibe}
                zh={zh}
                change={(vibe) => set({ ...draft, vibe })}
              />
            )}
            {draft.caps.includes("mapping") && (
              <>
                <label>
                  {zh
                    ? "允许的服务端口（例如 80,443,8000-8100）"
                    : "Allowed service ports (e.g. 80,443,8000-8100)"}
                  <input
                    required
                    value={draft.ports}
                    onChange={(e) => set({ ...draft, ports: e.target.value })}
                  />
                </label>
                <div className="nvrow">
                  {["tcp", "udp"].map((k) => (
                    <label key={k}>
                      <input
                        type="checkbox"
                        checked={draft.protocols.includes(k)}
                        onChange={(e) =>
                          set({
                            ...draft,
                            protocols: e.target.checked
                              ? [...draft.protocols, k]
                              : draft.protocols.filter((c) => c !== k),
                          })
                        }
                      />
                      {k.toUpperCase()}
                    </label>
                  ))}
                </div>
              </>
            )}
            <label>
              <input
                type="checkbox"
                checked={draft.enabled}
                onChange={(e) => set({ ...draft, enabled: e.target.checked })}
              />{" "}
              {zh ? "启用此口令" : "Enable passcode"}
            </label>
            {draft.id && (
              <small>
                {zh
                  ? "保存或删除将断开使用该口令的会话，其他电脑需要重新验证。"
                  : "Saving or deleting disconnects its sessions and requires pairing again."}
              </small>
            )}
            {msg && <p role="alert">{msg}</p>}
            <div className="nvrow">
              <button disabled={busy || !draft.caps.length} className="primary">
                {zh ? "保存" : "Save"}
              </button>
              {draft.id && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    remove === draft.id
                      ? void run("delete", { id: draft.id })
                      : confirm(draft.id)
                  }
                >
                  {remove === draft.id
                    ? zh
                      ? "确认删除"
                      : "Confirm delete"
                    : zh
                      ? "删除"
                      : "Delete"}
                </button>
              )}
            </div>
          </form>
        </Panel>
      )}
    </section>
  );
}

export type MapRule = {
  target: string;
  kind: string;
  entry: number;
  route: string;
  service: string;
};
export function describe(r: MapRule) {
  const [, protocol, source, mode] = (r.service || "").split(":");
  return protocol
    ? protocol.toUpperCase() +
        " " +
        source +
        " → " +
        r.entry +
        (mode === "http" ? " · HTTP" : "")
    : String(r.entry);
}
export function Mapping({
  zh,
  peers,
  target,
  select,
  initial,
  access,
  busy,
  act,
}: {
  zh: boolean;
  peers: Device[];
  target: string;
  select: (id: string) => void;
  initial: string;
  access: Access;
  busy: boolean;
  act: (fn: () => Promise<unknown>) => Promise<void>;
}) {
  const [kind, direction] = useState("forward"),
    [source, from] = useState("8080"),
    [entry, to] = useState("8089"),
    [protocol, proto] = useState("tcp"),
    [web, http] = useState(true),
    [route, path] = useState(initial),
    [remember, auto] = useState(false);
  const peer = peers.find((p) => p.id === target);
  const local = kind === "reverse";
  const usable = access[target]?.grants.some((g) => g.caps.includes("mapping"));
  const online = peer && Date.now() / 1000 - peer.last_seen < 15;
  const address = "127.0.0.1:";
  async function create() {
    const opened: { id: string; rule: MapRule }[] = [];
    try {
      for (const p of protocol === "both" ? ["tcp", "udp"] : [protocol]) {
        const rule = {
          target,
          kind,
          route,
          confirm: route === "relay",
          entry: Number(entry),
          remember,
          service: [
            "inline",
            p,
            Number(source),
            web && p === "tcp" ? "http" : "raw",
          ].join(":"),
        };
        const { id } = await request<{ id: string }>("start", {
          autoCredential: true,
          request: rule,
        });
        opened.push({ id, rule });
      }
    } catch (e) {
      for (const { id, rule } of opened) {
        if (remember) await request("forget", rule).catch(() => {});
        await request("stop", { id }).catch(() => {});
      }
      throw e;
    }
  }
  return (
    <section>
      <form
        className="nv-fields"
        onSubmit={(e) => {
          e.preventDefault();
          void act(create);
        }}
      >
        <div className="nvrow">
          <select
            aria-label={zh ? "设备" : "Device"}
            value={target}
            onChange={(e) => select(e.target.value)}
            required
          >
            <option value="">{zh ? "选择设备" : "Select device"}</option>
            {peers.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name} · {p.id}
              </option>
            ))}
          </select>
          <select value={kind} onChange={(e) => direction(e.target.value)}>
            <option value="forward">
              {zh ? "远程 → 本机" : "Remote → Local"}
            </option>
            <option value="reverse">
              {zh ? "本机 → 远程" : "Local → Remote"}
            </option>
          </select>
        </div>
        <div className="nvrow">
          <label>
            {local
              ? zh
                ? "本机服务"
                : "Local service"
              : zh
                ? "远程服务"
                : "Remote service"}{" "}
            · {address}
            <input
              type="number"
              min="1"
              max="65535"
              required
              value={source}
              onChange={(e) => from(e.target.value)}
            />
          </label>
          →
          <label>
            {local
              ? zh
                ? "远程入口"
                : "Remote listener"
              : zh
                ? "本机入口"
                : "Local listener"}{" "}
            · {address}
            <input
              type="number"
              min="1"
              max="65535"
              required
              value={entry}
              onChange={(e) => to(e.target.value)}
            />
          </label>
          <select value={protocol} onChange={(e) => proto(e.target.value)}>
            <option value="tcp">TCP</option>
            <option value="udp">UDP</option>
            <option value="both">TCP + UDP</option>
          </select>
        </div>
        {protocol !== "udp" && (
          <label>
            <input
              type="checkbox"
              checked={web}
              onChange={(e) => http(e.target.checked)}
            />{" "}
            {zh
              ? "网页兼容模式 · 修正 HTTP 和 WebSocket 的主机及端口，仅适用于明文 HTTP/1。HTTPS、SSH 和数据库请取消勾选"
              : "Web compatibility · Adjust HTTP and WebSocket host and port for plain HTTP/1 only. Turn off for HTTPS, SSH and databases."}
          </label>
        )}
        <div className="nvrow">
          <select value={route} onChange={(e) => path(e.target.value)}>
            <option value="direct">P2P</option>
            <option value="relay">{zh ? "高速中继" : "Relay"}</option>
          </select>
          <label>
            <input
              type="checkbox"
              checked={remember}
              onChange={(e) => auto(e.target.checked)}
            />
            {zh ? " 自动恢复" : " Auto-resume"}
          </label>
          <button className="primary" disabled={busy || !usable || !online}>
            {busy
              ? zh
                ? "正在连接…"
                : "Connecting…"
              : zh
                ? "创建映射"
                : "Create mapping"}
          </button>
        </div>
        {peer && (!online || !usable) && (
          <small>
            {!online
              ? zh
                ? "对端离线"
                : "Peer offline"
              : zh
                ? "请先编辑设备卡片，验证具有端口映射权限的口令。"
                : "Edit the device card to verify a passcode with mapping access."}
          </small>
        )}
      </form>
    </section>
  );
}
