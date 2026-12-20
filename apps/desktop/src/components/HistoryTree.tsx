import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import type { Tool } from "../lib/localVibe";

type Entry = {
  key: string;
  path: string;
  id: string;
  title: string;
  updatedAt: number | null;
};
type Page = { items: Entry[]; more: boolean; partial: boolean };
type Props = { tool: string; zh: boolean; project?: string };

function Updated({ value, zh }: { value: number | null; zh: boolean }) {
  if (!value) return null;
  const date = new Date(value);
  return (
    <time title={date.toLocaleString()}>
      {date.toLocaleString(zh ? "zh-CN" : "en-GB", {
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        hour12: false,
      })}
    </time>
  );
}

function Branch({
  tool,
  zh,
  project,
}: {
  tool: string;
  zh: boolean;
  project: Entry;
}) {
  const [open, setOpen] = useState(false);
  const folder = project.path.split(/[\\/]/).filter(Boolean).at(-1);
  return (
    <div className="history-project">
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        <span>
          {open ? "▾" : "▸"}{" "}
          {folder ||
            (project.key
              ? zh
                ? "目录未知"
                : "Unknown directory"
              : zh
                ? "未关联项目"
                : "No project")}
        </span>
        <Updated value={project.updatedAt} zh={zh} />
        {project.path && <small>{project.path}</small>}
      </button>
      {open && <Rows tool={tool} zh={zh} project={project.key} />}
    </div>
  );
}

function Rows({ tool, zh, project }: Props) {
  const [page, setPage] = useState<Page>({
    items: [],
    more: false,
    partial: false,
  });
  const [offset, load] = useState(0);
  const [attempt, retry] = useState(0);
  const [status, setStatus] = useState("loading");
  const projects = project === undefined;
  const t = (a: string, b: string) => (zh ? a : b);
  useEffect(() => {
    let active = true;
    invoke<Page>("company", {
      op: "vibeHistory",
      data: { tool, project, offset },
    }).then(
      (next) => {
        if (!active) return;
        setPage((old) => {
          const all = offset ? [...old.items, ...next.items] : next.items;
          return {
            ...next,
            items: Array.from(
              new Map(
                all.map((row) => [projects ? row.key : row.id, row]),
              ).values(),
            ),
          };
        });
        setStatus("ready");
      },
      () => {
        if (active) setStatus("error");
      },
    );
    return () => {
      active = false;
    };
  }, [tool, project, offset, attempt, projects]);
  return (
    <div className="history-rows">
      {page.items.map((item) =>
        projects ? (
          <Branch key={item.key} tool={tool} project={item} zh={zh} />
        ) : (
          <div className="history-session" key={item.id}>
            <span title={item.id}>
              {item.title ||
                t("未命名会话", "Untitled") + " · " + item.id.slice(0, 8)}
            </span>
            <Updated value={item.updatedAt} zh={zh} />
          </div>
        ),
      )}
      {page.partial && (
        <small>
          {t(
            "部分记录缺少可读目录，已跳过。",
            "Some directories could not be read.",
          )}
        </small>
      )}
      {status === "loading" ? (
        <small role="status">{t("正在读取…", "Loading…")}</small>
      ) : status === "error" ? (
        <button
          onClick={() => {
            setStatus("loading");
            retry((n) => n + 1);
          }}
        >
          {t("索引不可读，重试", "Index unavailable. Retry")}
        </button>
      ) : !page.items.length ? (
        <small>{t("未发现可读历史", "No readable history")}</small>
      ) : page.more ? (
        <button
          onClick={() => {
            setStatus("loading");
            load((n) => n + 5);
          }}
        >
          {projects
            ? t("加载更多项目", "More projects")
            : t("加载更多会话", "More sessions")}
        </button>
      ) : null}
    </div>
  );
}

export function HistoryTree({
  tool,
  zh,
  capability,
}: Props & { capability: Tool["capability"] }) {
  const [open, setOpen] = useState(false);
  const api =
    tool === "codex"
      ? "App Server"
      : tool === "claude"
        ? "Agent SDK"
        : "ACP · agy acp";
  const labels = {
    available: zh ? "子命令可用" : "Command available",
    missing: zh ? "未检测到 CLI" : "CLI not detected",
    unknown: zh ? "可用性未知" : "Unknown",
    unsupported: zh ? "不支持" : "Unsupported",
    detected: zh ? "已发现包，未验证" : "Package found, unverified",
  };
  return (
    <div className="history-tree">
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        <span>
          {open ? "▾" : "▸"} {zh ? "项目与会话" : "Projects & sessions"}
        </span>
        <small>
          {api} · {labels[capability ?? "unknown"]}
        </small>
      </button>
      {open && <Rows tool={tool} zh={zh} />}
    </div>
  );
}
