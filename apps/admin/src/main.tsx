import { useState, useEffect } from "react";
import { createRoot } from "react-dom/client";
import {
  Layout,
  ConfigProvider,
  Menu,
  Typography,
  Button,
  Input,
  Card,
  Table,
  Space,
  Modal,
  Checkbox,
  InputNumber,
  Switch,
  Tag,
  Alert,
  Statistic,
  Row,
  Col,
  Popconfirm,
} from "antd";
import zhCN from "antd/locale/zh_CN";
type RowData = Record<string, string | number | null>;
type Data = Record<string, RowData[]>;
const resources: Record<string, string> = {
  overview: "数据总览",
  users: "企业成员",
  devices: "设备审批",
  services: "发布服务",
  sessions: "业务连接",
  totals: "本月用户用量",
  traffic: "流量明细",
  holds: "积分流水",
  audit: "操作审计",
};
const rights = [
  "登录",
  "P2P 直连",
  "发起付费中继",
  "接受中继",
  "控制桌面",
  "被控制",
  "发布服务",
  "端口映射",
  "远程创建入口",
  "远程终端",
  "读文件",
  "写文件",
];
const fields: Record<string, string> = {
  id: "编号",
  name: "名称",
  sub: "账号",
  department: "部门",
  enabled: "启用",
  approved: "审批",
  cap: "月度上限",
  tail: "待累计",
  policy: "权限",
  protocol: "协议",
  port: "端口",
  grantee: "授权设备",
  owner: "发布设备",
  last_seen: "最近在线",
  payer: "付费人",
  src: "源设备",
  dst: "目标设备",
  kind: "业务",
  route: "线路",
  entry: "映射入口",
  started: "开始",
  ended: "结束",
  sent: "上行",
  received: "下行",
  bytes: "中继流量",
  month: "月份",
  device: "设备",
  target: "目标设备",
  business: "业务编号",
  points: "预留积分",
  used: "应结积分",
  state: "结算状态",
  created: "创建时间",
  ts: "时间",
  actor: "操作者",
  event: "操作",
  object: "对象",
  reason: "结束原因",
};
const visible: Record<string, string> = {
  users: "sub name department enabled cap tail policy",
  devices: "id name sub approved last_seen cap policy",
  services: "name protocol port owner grantee",
  sessions: "src dst payer kind entry route sent received started ended reason",
  totals: "sub kind bytes",
  traffic: "month sub device kind target business bytes",
  holds: "sub id points bytes used state created",
  audit: "ts actor event object",
};
const terms: Record<string, string> = {
  relay: "高速中继",
  direct: "免费直连",
  forward: "正向映射",
  reverse: "反向映射",
  desktop: "远程桌面",
  terminal: "远程终端",
  files: "文件下载",
  upload: "文件上传",
  active: "使用中",
  done: "已完成",
  settle: "待结算",
  release: "待释放",
  unknown: "需核对",
  declined: "预留被拒",
  creating: "正在预留",
};
const gb = (n: number) =>
  (n / 1e9).toLocaleString("zh-CN", { maximumFractionDigits: 5 }) + " GB";
function cell(k: string, v: RowData[string]) {
  if (v == null)
    return k === "ended" ? <Tag color="processing">进行中</Tag> : "—";
  if (["last_seen", "created", "started", "ended", "ts"].includes(k))
    return v
      ? new Date(+v * 1000).toLocaleString("zh-CN", { hour12: false })
      : "未上线";
  if (["approved", "enabled"].includes(k))
    return <Tag color={v ? "green" : "orange"}>{v ? "已开通" : "未开通"}</Tag>;
  if (["bytes", "sent", "received", "cap", "tail"].includes(k)) return gb(+v);
  if (k === "policy")
    return rights.filter((_, i) => +v & (1 << i)).join("、") || "无权限";
  if (k === "route")
    return <Tag color={v === "relay" ? "gold" : "blue"}>{terms[v]}</Tag>;
  const str = String(v);
  return str.length >= 32 ? (
    <Typography.Text copyable={{ text: str }} title={str}>
      {str.slice(0, 10)}…
    </Typography.Text>
  ) : (
    (terms[str] ?? str)
  );
}
const webAdmin = location.pathname === "/admin" || location.pathname === "/admin/";
function App() {
  const [token, key] = useState(""),
    [data, load] = useState<Data>(),
    [page, select] = useState("overview"),
    [search, filter] = useState(""),
    [error, fail] = useState(""),
    [edit, set] = useState<RowData>(),
    [pending, spin] = useState(false);
  async function fetchAdmin(op: string, body: object = {}) {
    const r = await fetch((webAdmin ? "/admin/api/" : "/api/v1/admin-") + op, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        ...(webAdmin ? {} : { Authorization: "Bearer " + token }),
      },
      body: JSON.stringify(body),
      cache: "no-store",
    });
    if (webAdmin && (r.status === 401 || r.status === 403)) {
      load(undefined);
      set(undefined);
      throw Error("管理员授权已失效，请重新登录。");
    }
    if (!r.ok) throw Error("授权失败或请求被拒绝，请检查管理员权限。");
    return r.json();
  }
  async function refresh() {
    try {
      load(await fetchAdmin("overview"));
      fail("");
    } catch (e) {
      fail(String(e));
    }
  }
  useEffect(() => {
    if (webAdmin) void refresh();
  }, []);
  useEffect(() => {
    if (!data) return;
    const t = setInterval(refresh, 10000);
    return () => clearInterval(t);
  }, [!!data, token]);
  async function mutate(op: string, body: object) {
    spin(true);
    try {
      await fetchAdmin(op, body);
      set(undefined);
      await refresh();
    } catch (e) {
      fail(String(e));
    } finally {
      spin(false);
    }
  }
  if (!data && webAdmin)
    return (
      <Card style={{ maxWidth: 420, margin: "15vh auto" }}>
        {error ? <><Alert type="error" message={error} /><Button href="/admin">重新登录</Button></> : "正在加载企业控制台…"}
      </Card>
    );
  if (!data)
    return (
      <Card style={{ maxWidth: 420, margin: "15vh auto" }}>
        <Space direction="vertical" size={20} style={{ width: "100%" }}>
          <Typography.Title level={3}>
            skillto-n-vibe · 企业管理
          </Typography.Title>
          <Input.Password
            placeholder="管理服务访问凭据"
            value={token}
            onPressEnter={refresh}
            onChange={(e) => key(e.target.value)}
          />
          {error && <Alert type="error" message={error} />}
          <Button type="primary" block onClick={refresh}>
            进入控制台
          </Button>
        </Space>
      </Card>
    );
  const list = (p: string) => {
    const rows = data![p].filter(
      (r) =>
        (p !== "sessions" || page !== "overview" || !r.ended) &&
        JSON.stringify(r).toLowerCase().includes(search.toLowerCase()),
    );
    const cols = visible[p]
      .split(" ")
      .map((k) => ({
        title: fields[k],
        dataIndex: k,
        render: (v: RowData[string]) => cell(k, v),
      }));
    const action = {
      title: "管理",
      key: "manage",
      fixed: "right" as const,
      render: (_: unknown, row: RowData) =>
        ["users", "devices"].includes(p) ? (
          <Button
            onClick={() =>
              set({
                ...row,
                type: p === "users" ? "user" : "device",
                id: row.id ?? row.sub,
                enabled: row.enabled ?? row.approved,
              })
            }
          >
            审批与权限
          </Button>
        ) : !row.ended ? (
          <Popconfirm
            title="确认终止相关连接？"
            onConfirm={() =>
              mutate(p === "sessions" ? "stop" : "revoke", { id: row.id })
            }
          >
            <Button danger>停用</Button>
          </Popconfirm>
        ) : null,
    };
    return (
      <Table
        size="middle"
        scroll={{ x: "max-content" }}
        rowKey={(r) => JSON.stringify(r)}
        columns={
          ["users", "devices", "services", "sessions"].includes(p)
            ? [...cols, action]
            : cols
        }
        dataSource={rows}
        pagination={{ pageSize: 12, showSizeChanger: false }}
      />
    );
  };
  function download() {
    const keys = visible[page].split(" ");
    const csv = [
      keys.map((k) => fields[k]),
      ...data![page]
        .filter((r) =>
          JSON.stringify(r).toLowerCase().includes(search.toLowerCase()),
        )
        .map((r) =>
          keys.map((k) => String(r[k] ?? "").replace(/^[=+@\-\t\r]/, "'$&")),
        ),
    ]
      .map((row) =>
        row.map((v) => '"' + v.replaceAll('"', '""') + '"').join(","),
      )
      .join("\r\n");
    const url = URL.createObjectURL(
      new Blob(["\ufeff" + csv], { type: "text/csv" }),
    );
    const a = document.createElement("a");
    a.href = url;
    a.download = page + ".csv";
    a.click();
    URL.revokeObjectURL(url);
  }
  const stats = [
    ["已审批设备", data.devices.filter((d) => d.approved).length],
    [
      "在线设备",
      data.devices.filter((d) => Date.now() / 1000 - Number(d.last_seen) < 15)
        .length,
    ],
    ["进行中", data.sessions.filter((x) => !x.ended).length],
    [
      "本月中继",
      gb(
        data.totals
          .reduce((n, r) => n + Number(r.bytes), 0),
      ),
    ],
  ] as const;
  return (
    <Layout style={{ minHeight: "100vh" }}>
      <Layout.Sider breakpoint="lg" collapsedWidth="0" width={216}>
        <div
          style={{
            padding: "32px 24px",
            color: "#6ce1cf",
            fontSize: 19,
            fontWeight: 700,
          }}
        >
          skillto-n-vibe
        </div>
        <Menu
          theme="dark"
          selectedKeys={[page]}
          items={Object.entries(resources).map(([key, label]) => ({
            key,
            label,
          }))}
          onClick={(e) => {
            select(e.key);
            filter("");
          }}
        />
      </Layout.Sider>
      <Layout.Content style={{ padding: "34px 4%", minWidth: 0 }}>
        <Row align="middle" justify="space-between">
          <Typography.Title level={2}>{resources[page]}</Typography.Title>
          <Space>
            <Button onClick={refresh}>刷新</Button>
            <Button
              onClick={async () => {
                if (webAdmin) {
                  const result = await fetch("/admin/logout", { method: "POST" }).catch(() => null);
                  if (!result?.ok) return fail("退出失败，请重试。");
                  location.replace("/admin/signed-out");
                  return;
                }
                key("");
                load(undefined);
                set(undefined);
              }}
            >
              退出
            </Button>
          </Space>
        </Row>
        {error && <Alert type="error" message={error} />}
        {page === "overview" && (
          <Row gutter={[16, 16]} style={{ margin: "18px 0 24px" }}>
            {stats.map(([k, v]) => (
              <Col key={k} xs={12} xl={6}>
                <Card>
                  <Statistic title={k} value={v} />
                </Card>
              </Col>
            ))}
          </Row>
        )}
        <Card
          title={page === "overview" ? "当前连接" : resources[page]}
          extra={
            <Space>
              <Input
                allowClear
                placeholder="筛选账号、设备或业务"
                value={search}
                onChange={(e) => filter(e.target.value)}
              />
              {page !== "overview" && (
                <Button onClick={download}>导出 CSV</Button>
              )}
            </Space>
          }
        >
          {list(page === "overview" ? "sessions" : page)}
        </Card>
        <Typography.Paragraph type="secondary">
          每 10 秒更新。流量使用十进制 GB，导出为字节。仅展示受管业务，近 500
          条会话与积分流水。明细展示最近 1000 条，本月汇总按北京时间统计全部记录。
        </Typography.Paragraph>
        {edit && (
          <Modal
            open
            title={String(edit.name) + " · 独立授权"}
            confirmLoading={pending}
            onCancel={() => set(undefined)}
            onOk={() => mutate("policy", { ...edit, enabled: !!edit.enabled })}
          >
            <Space direction="vertical" size={18} style={{ width: "100%" }}>
              <Space>
                审批通过{" "}
                <Switch
                  checked={!!edit.enabled}
                  onChange={(v) => set({ ...edit, enabled: +v })}
                />
              </Space>
              {edit.type === "user" && (
                <Input
                  placeholder="所属部门"
                  value={String(edit.department ?? "")}
                  onChange={(e) => set({ ...edit, department: e.target.value })}
                />
              )}
              <div>
                月度中继上限（GB）{" "}
                <InputNumber
                  min={0}
                  max={1000000}
                  value={Number(edit.cap) / 1e9}
                  onChange={(n) =>
                    set({ ...edit, cap: Math.round((n ?? 0) * 1e9) })
                  }
                />
              </div>
              <div>
                {rights.map((k, i) => (
                  <Checkbox
                    style={{ width: "47%", margin: "6px 0" }}
                    key={k}
                    checked={!!(Number(edit.policy) & (1 << i))}
                    onChange={() =>
                      set({ ...edit, policy: Number(edit.policy) ^ (1 << i) })
                    }
                  >
                    {k}
                  </Checkbox>
                ))}
              </div>
              <Alert
                type="info"
                message="账号和设备均须审批并开启登录。最终权限取两者交集。中继上限为 0 时禁止消费。"
              />
            </Space>
          </Modal>
        )}
      </Layout.Content>
    </Layout>
  );
}
createRoot(document.getElementById("root")!).render(
  <ConfigProvider
    locale={zhCN}
    theme={{ token: { colorPrimary: "#215bd7", borderRadius: 9 } }}
  >
    <App />
  </ConfigProvider>,
);
