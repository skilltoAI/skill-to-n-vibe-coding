import { Models } from "./Vibe";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { IconCpu, IconRefresh, IconShield } from "./Icons";
import "./local-vibe.css";
import { HistoryTree } from "./HistoryTree";

import { readScan, type Scan, type Tool } from "../lib/localVibe";

function Mark({ name }: { name: string }) {
  const paths: Record<string, string> = {
    Codex: "M8 6l-6 6 6 6M16 6l6 6-6 6M14 4l-4 16",
    "Claude Code":
      "M12 2v20M2 12h20M7 3.34l10 17.32M3.34 7l17.32 10M17 3.34L7 20.66M20.66 7L3.34 17",
    Antigravity: "M2 19C8 18 8 5 12 5s4 13 10 14M9 16q3-4 6 0",
    Grok: "M3 21 21 3M6 18A8 8 0 0 1 17 6M18 6A8 8 0 0 1 7 18",
    Cursor: "M12 2l9 5v10l-9 5-9-5V7zM3 7l9 5 9-5M12 12v10M3 7l9 10 9-10",
    Ollama:
      "M6 10Q3 0 7 3l3 5h4l3-5q4-3 1 7c6 14-18 14-12 0M9 12v1m6-1v1M11 16h2",
  };
  return (
    <span className="vibe-mark" aria-hidden="true">
      {paths[name] ? (
        <svg
          width="24"
          height="24"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.9"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d={paths[name]} />
        </svg>
      ) : (
        <IconCpu size={24} />
      )}
    </span>
  );
}

export default function LocalVibe({ zh }: { zh: boolean }) {
  const [round, rescan] = useState(0);
  const [tools, setTools] = useState<Tool[]>([]);
  const [state, setState] = useState<"busy" | "ready" | "error">("busy");
  const t = (cn: string, en: string) => (zh ? cn : en);
  useEffect(() => {
    let active = true;
    invoke<Scan>("company", { op: "localVibe", data: {} })
      .then(readScan)
      .then(
        (rows) => {
          if (!active) return;
          setTools(rows);
          setState("ready");
        },
        () => {
          if (!active) return;
          setTools([]);
          setState("error");
        },
      );
    return () => {
      active = false;
    };
  }, [round]);

  function row(tool: Tool) {
    const { name, desktop, cli, plan, models, runtime } = tool;
    const installed = desktop || cli;
    const source = [
      desktop && t("桌面端", "Desktop"),
      cli && "CLI" + (tool.version ? " " + tool.version : ""),
    ]
      .filter(Boolean)
      .join(" + ");
    const subscription = tool.apiKey
      ? "API Key"
      : plan
        ? t("订阅 ", "Plan ") + plan
        : t("订阅未知", "Plan unknown");
    const login =
      tool.login === "signed_in"
        ? t("已登录", "Signed in")
        : tool.login === "signed_out"
          ? t("未登录", "Signed out")
          : t("登录状态未知", "Sign-in unknown");
    const origin = (
      {
        standalone: t("独立安装", "Standalone"),
        package_manager: t("包管理器", "Package manager"),
        desktop_app: t("桌面应用内置", "Bundled"),
        other: "PATH",
      } as Record<string, string>
    )[tool.source ?? ""];
    const count = models.length
      ? t(`${models.length} 个模型`, `${models.length} models`)
      : t("未发现模型文件", "No models found");
    return (
      <div className="vibe-row" key={name + round}>
        <Mark name={name} />
        <div>
          <strong>{name}</strong>
          <div className="vibe-detail" title={origin}>
            {runtime
              ? [source, count].filter(Boolean).join(" · ")
              : installed
                ? [source, login, subscription].join(" · ")
                : t("未找到应用或命令行工具", "No app or CLI found")}
          </div>
        </div>
        <span className={installed ? "vibe-found" : "vibe-absent"}>
          {installed ? t("已安装", "Installed") : t("未检测到", "Not detected")}
        </span>
        {state === "ready" &&
          tool.id &&
          ["claude", "codex", "antigravity"].includes(tool.id) && (
            <HistoryTree tool={tool.id} capability={tool.capability} zh={zh} />
          )}
        {(tool.id === "codex" ||
          tool.id === "claude" ||
          tool.id === "antigravity") &&
          cli &&
          state === "ready" && <Models zh={zh} tool={tool.id} round={round} />}
        {models.length > 0 && (
          <details>
            <summary>{t("查看模型", "View models")}</summary>
            {models.map((m, i) => (
              <div key={i}>{m}</div>
            ))}
          </details>
        )}
        {tool.limited && (
          <small>
            {t(
              "目录较大，结果可能不完整",
              "Large directory, results may be incomplete",
            )}
          </small>
        )}
      </div>
    );
  }

  return (
    <div className="vibe-panel">
      <h2>{t("本地vibe", "Local vibe")}</h2>
      <p>
        {t(
          "查看这台电脑上的编程工具、订阅和本地模型",
          "Coding tools, subscriptions and models on this computer",
        )}
      </p>
      <div className="vibe-list" aria-busy={state === "busy"}>
        {[false, true].map((runtime) => {
          const group = tools.filter((tool) => tool.runtime === runtime);
          if (!group.length) return null;
          return (
            <div key={String(runtime)}>
              <h3>
                {runtime
                  ? t("本地模型", "Local models")
                  : t("Vibe Coding工具", "Vibe Coding tools")}
              </h3>
              {group.map(row)}
            </div>
          );
        })}
      </div>
      <small>
        {t(
          "生图能力以工具模型清单为准。暂未发现可用的内建视频生成接口。",
          "See each tool’s models for built-in images. Video generation unavailable.",
        )}
      </small>
      <div role="status">
        {state === "error" &&
          t(
            "扫描失败，请检查登录状态后重试。",
            "Scan failed. Check your session and retry.",
          )}
      </div>
      <button
        className="primary"
        disabled={state === "busy"}
        onClick={() => {
          setState("busy");
          rescan((n) => n + 1);
        }}
      >
        <IconRefresh size={16} />
        {state === "busy"
          ? t("正在扫描…", "Scanning…")
          : t("重新扫描", "Scan again")}
      </button>
      <small>
        <IconShield size={15} />
        {t(
          "结果仅在本机展示。订阅来自工具和本地缓存，以服务商为准。",
          "Results stay on this device. Plans come from tools and local cache.",
        )}
      </small>
    </div>
  );
}
