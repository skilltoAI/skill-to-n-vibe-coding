# Happy / skillto-n-vibe · Codex 管理接口

## 2.4.0 覆盖规则

当前组合口令仅选择工具、模型与项目。项目内全部会话随索引更新，支持的管理操作由 capabilities 返回。恢复后按项目规则可见。独立实验室的显式文件夹登记接口保留，组合口令不授予任意目录创建或注册。 下文不一致的授权约束仅适用于旧版。


2026-12-20 联调契约。保留 [V1 九项工具](vibe-contract.md)，只在 happy profile 新增 `snv_vibe_manage`。沿用 structuredContent 的 ok、data、error。遇到旧客户端、缺少工具或 UNSUPPORTED 时保留 V1 浏览与聊天，隐藏管理写操作。不能通过普通终端、MCP 转发原始 RPC 或模型推理来替代管理操作。

## 请求

每次传 deviceId、grantId、revision、toolId="codex"、operation、requestId。写操作再传 expectedVersion（不透明字符串，取自目标 version）。requestId 每次新动作唯一，同一动作重试须完全相同。旧授权版本返回 AUTH_CHANGED，资源版本冲突返回 VERSION_CONFLICT。先刷新再让用户重新决定。不得自动重试结果不明的变更。

```json
{"deviceId":"123456789","grantId":"g","revision":"g","toolId":"codex","operation":"capabilities","requestId":"q1"}
```

以下表格只列附加字段和 data。所有能力以实际返回为准，不按工具间权限并集推断。capabilities 分工具、项目、会话三层查询，写前按目标重新获取。版本是共享资源的版本，与授权版本分开。

| operation | 附加字段 | 成功示例 |
| --- | --- | --- |
| capabilities | 可选 projectId，查会话再传 sessionId | `{"operations":["project.update","project.unshare"],"version":"1","confirmation":[],"desktop":"manual_required"}` |
| project.folders | 可选 query、cursor | `{"items":[{"folderRef":"f","name":"Demo","version":"1","expiresAt":1797705932000}],"nextCursor":null}` |
| project.register | folderRef、name、expectedVersion 取目录行 version | `{"projectId":"p","version":"2","shared":true}` |
| project.update | projectId、name、expectedVersion | `{"projectId":"p","version":"3","shared":true}` |
| project.unshare | projectId、expectedVersion | `{"projectId":"p","version":"4","shared":false}` |
| session.archived | projectId，可选 query、cursor | `{"items":[{"sessionId":"s","title":"Demo","updatedAt":1797705932000,"version":"2","archived":true}],"nextCursor":null}` |
| session.rename | projectId、sessionId、name、expectedVersion | `{"sessionId":"s","version":"2","archived":false}` |
| session.hide | projectId、sessionId、expectedVersion | `{"sessionId":"s","version":"3","hidden":true}` |
| session.archive | projectId、sessionId、expectedVersion | `{"sessionId":"s","version":"3","archived":true}` |
| session.restore | projectId、sessionId、expectedVersion | `{"sessionId":"s","version":"4","archived":false,"hidden":true}` |
| session.delete | 默认关闭，未核实子会话影响范围时不可用 | `UNSUPPORTED` |
| desktop.attachSession | projectId、sessionId，只读指引 | `{"status":"manual_required","instructions":"…"}` |

## 展示与限制

- 工具层可返回 project.folders、project.register。项目层可返回 project.update、project.unshare、session.archived。会话层可返回 session.rename、session.hide、session.archive、session.restore、desktop.attachSession。仅显示 operations 中的入口。归档及恢复仅在协议、授权与影响范围均可验证时支持。恢复不自动重新共享，隐藏或解除共享后清除选择和缓存。
- 目录引用来自提供端的显式选择，短期有效，不接受路径。名称去除两端空白后 1–80 字，不允许控制字符、斜杠、反斜杠和点目录。两个列表每页最多 5 项。V1 projects / sessions 继续用于正常列表，附加 version。项目可带 shared、directoryAvailable、desktop，未核实桌面归类用 manual_required。时间为 Unix 毫秒。
- 写成功后刷新受影响列表。解除共享和隐藏仅对当前授权生效。提示用户确认解除共享、隐藏和原生会话变更。原生操作影响 Codex 自身，区别于显示名和共享关系。无法确认权限、范围或协议时不展示相应能力。不可用的协议操作不能模拟成功。
- 失败码除 V1 外增加 VERSION_CONFLICT、FOLDER_EXPIRED、ALREADY_EXISTS。SESSION_BUSY 表示有在途任务，IDEMPOTENCY_CONFLICT 表示同一请求编号被用于不同参数。OUTCOME_UNKNOWN 需人工核实。不要向接收端返回绝对路径、原生标识、对话片段或原始诊断。
