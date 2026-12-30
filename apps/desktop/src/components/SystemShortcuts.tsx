import { invoke } from "@tauri-apps/api/core";
import { useLayoutEffect, useState } from "react";
import { api } from "../lib/api";
import { useT } from "../lib/i18n";
import { pageFullscreen, SHORTCUT_MODES, type ShortcutStatus } from "../lib/keyboard-lock";
import { OS } from "../lib/platform";
import type { RemoteSession } from "../lib/session";
import { IconKeyboard, IconWarn } from "./Icons";

// 只有 Windows 桌面版的 WebView2 能在保持原窗口大小的同时进入网页全屏并锁定键盘。
const WINDOWED = api.kind === "desktop" && OS === "win";
const MAC_NATIVE = api.kind === "desktop" && OS === "mac";
let shortcutToken = 0;
let attemptedPermission = false;

function bindMacShortcuts(screen: HTMLElement, popoutLabel: string | undefined, report: (status: ShortcutStatus) => void) {
  const doc = screen.ownerDocument;
  const window = doc.defaultView!;
  const abort = new AbortController();
  const { signal } = abort;
  const token = ++shortcutToken;
  let suspended = false;
  let active = false;
  let generation = 0;
  let pending = Promise.resolve();
  const eligible = () => !signal.aborted && !suspended && !doc.hidden && doc.hasFocus() && screen.contains(doc.activeElement);
  const set = (on: boolean, request = false) => {
    active = on;
    const id = ++generation;
    if (!on) report("off");
    pending = pending.then(async () => {
      if (on && (id !== generation || !eligible())) return;
      const ok = await invoke<boolean>("remote_shortcuts", { token, active: on, request, popoutLabel }).catch(() => false);
      if (id === generation && on && eligible()) report(ok ? "locked" : "failed");
    });
  };
  const sync = () => set(eligible());
  const blur = () => set(false);
  screen.addEventListener("focusin", sync, { signal });
  screen.addEventListener("focusout", blur, { signal });
  screen.addEventListener("snv-keyboard-release", () => { suspended = true; blur(); }, { signal });
  screen.addEventListener("pointerdown", () => {
    suspended = false;
    if (!eligible()) return;
    set(true, !attemptedPermission);
    attemptedPermission = true;
  }, { signal });
  window.addEventListener("focus", () => { suspended = false; sync(); }, { signal });
  window.addEventListener("blur", blur, { signal });
  window.addEventListener("pagehide", blur, { signal });
  doc.addEventListener("visibilitychange", sync, { signal });
  window.addEventListener("snv-shortcut-disabled", (event) => {
    if ((event as CustomEvent<number>).detail === token && eligible()) {
      active = false;
      report("failed");
    }
  }, { signal });
  window.addEventListener("snv-shortcut-key", (event) => {
    const key = (event as CustomEvent<{ token: number; code: string; down: boolean; repeat: boolean; command: boolean; control: boolean }>).detail;
    if (!active || !eligible() || key?.token !== token) return;
    screen.dispatchEvent(new KeyboardEvent(key.down ? "keydown" : "keyup", {
      code: key.code, key: key.code === "Space" ? " " : key.code,
      metaKey: key.command, ctrlKey: key.control, repeat: key.repeat, bubbles: true, cancelable: true,
    }));
  }, { signal });
  sync();
  return () => { abort.abort(); blur(); };
}

export function ShortcutPicker({ s }: { s: RemoteSession }) {
  const t = useT();
  if (!WINDOWED || s.hostPlatform === "ios") return null;
  return (
    <>
      <div className="dd-sep" />
      <fieldset className="shortcut-modes" aria-describedby="shortcut-hint">
        <legend className="pop-title">{t("shortcuts.title")}</legend>
        {SHORTCUT_MODES.map((mode) => (
          <label key={mode} className="dd-item toggle">
            {t(`shortcuts.${mode}`)}
            <input type="radio" name="shortcuts" value={mode} checked={s.shortcutMode === mode}
              onChange={() => s.setShortcutMode(mode)} />
          </label>
        ))}
        <div id="shortcut-hint" className="dd-foot muted small">{t("shortcuts.hint")}</div>
      </fieldset>
    </>
  );
}

/** 主窗口和每个独立窗口只管自己的画面。仅观看、等首帧、重连时不占用快捷键。 */
export function SystemShortcuts({ s, screen, fullscreen, popoutLabel }: {
  s: RemoteSession; screen: HTMLElement; fullscreen: boolean; popoutLabel?: string;
}) {
  const t = useT();
  const [status, setStatus] = useState<ShortcutStatus>("off");
  const mode = !s.canCaptureKeyboard ? "local" : WINDOWED ? s.shortcutMode : "fullscreen";
  useLayoutEffect(() => {
    setStatus("off");
    if (MAC_NATIVE && mode !== "local") return bindMacShortcuts(screen, popoutLabel, setStatus);
    return pageFullscreen(screen.ownerDocument).bind(screen, mode, setStatus);
  }, [screen, mode, popoutLabel]);

  useLayoutEffect(() => {
    if (status !== "failed") return;
    screen.setAttribute("data-recover-shortcuts", "");
    return () => screen.removeAttribute("data-recover-shortcuts");
  }, [screen, status]);

  if (status === "off" || (!MAC_NATIVE && !fullscreen && mode !== "focus")) return null;
  return status === "locked" ? (
    <span className="badge" role="status" title={t("shortcuts.hint")}><IconKeyboard size={15} />{t("shortcuts.locked")}</span>
  ) : (
    <span className="badge warn" role="status"><IconWarn size={15} />{t("shortcuts.restore")}</span>
  );
}


const sourcePolls = new WeakMap<RemoteSession, { timer: number; readers: number }>();

function pollInputSources(s: RemoteSession) {
  let entry = sourcePolls.get(s);
  if (!entry) {
    const query = () => s.changeInputSource("Query");
    query();
    entry = { timer: window.setInterval(query, 1500), readers: 0 };
    sourcePolls.set(s, entry);
  }
  const poll = entry;
  poll.readers++;
  return () => {
    if (--poll.readers > 0) return;
    window.clearInterval(poll.timer);
    sourcePolls.delete(s);
  };
}

export function RemoteInputSources({ s, screen = s.screen }: { s: RemoteSession; screen?: HTMLElement }) {
  const t = useT();
  const enabled = s.canSetInputSource;
  useLayoutEffect(() => {
    if (enabled) return pollInputSources(s);
  }, [enabled, s]);
  if (!enabled) return null;
  const state = s.inputSources;
  const current = state?.sources.find(source => source.id === state.current);
  const language = current?.language.split(/[-_]/)[0];
  const label = language === "zh" ? "中" : language === "en" ? "EN" : language === "ja" ? "日" : current?.name ?? "…";
  const title = t("shortcuts.inputSource");
  return (
    <div className="tb-right">
      <button className="tb-btn" type="button" title={current?.name ?? title} aria-label={title}
        disabled={!current} onClick={() => { s.changeInputSource("Toggle"); screen.focus({ preventScroll: true }); }}>{label}</button>
      <select className="tb-btn" aria-label={title} value={state?.current ?? ""}
        onChange={event => { s.changeInputSource({ Select: event.target.value }); screen.focus({ preventScroll: true }); }}>
        <option value="" disabled>{title}</option>
        {state?.sources.map(source => <option key={source.id} value={source.id}>{source.name}</option>)}
      </select>
      {s.inputSourceError && <span role="status" className="badge warn">{t("shortcuts.inputSourceError")}</span>}
    </div>
  );
}
