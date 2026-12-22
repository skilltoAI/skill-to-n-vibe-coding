# Happy ↔ skillto-n-vibe / V1

新增九项工具见 [V2 增量契约](vibe-v2.md)。本文保留原十项接口定义。

## Claude 项目级模型约束

同账号原生项目和临时项目共用已有设备 grantId，会话继承项目 modelIds 与 actions。已单独获批的同账号设备对可使用 scope=owner-native-projects 的模型，此时模型不受临时目录限制，项目本身仍可标为 temporary。口令只显示提供端明确勾选的项目和模型。Claude 项目项返回 modelIds、actions、readOnly、temporary。客户端用项目 modelIds 过滤工具模型，空数组表示只读，不能回退到工具全部模型。按项目 actions 与设备、工具授权取交集。临时模型带 temporary=true、projectIds、expiresAt（毫秒）及 evidence=supportedModels，仅匹配列表内的 projectId 可选。无临时项目授权时不附加测试模型。模型列表来自已确认的发现结果，不代表实时登录或推理成功。旧端缺少项目字段时仍按原接口处理，提供端独立检查项目范围。

## 本机目录与文本派发（Windows / macOS 受管 Happy 0.3.5）

- `snv_vibe_catalog({"local":true})` 仅返回本机，原 `{}` 仍仅取远端。两次请求分开，Happy 可独立渲染本机。设备为实际九位 deviceId，grantId 为 `local`，revision 按登录会话生成。首次或手动更新另传 refresh=initial 或 manual。没有可用模型时设备带 `local:true, route:"local", readOnly:true, online:true`，工具带 `models:[], actions:["titles","path"]`。无需可调用模型。
- `snv_vibe_projects` 传目录三元组、`local:true`、toolId（支持 *），`snv_vibe_sessions` 另传原 toolId 和 projectId。子请求使用 grantId=local 即可路由，允许省略 local 标志。两者可带 query / cursor，每页 5 条，nextCursor 为空时结束。项目和会话 ID 为不透明值。只列目录、标题、更新时间，不开放历史正文或管理。
- 有本地模型候选时按工具和行标记 readOnly=false、modelIds，工具 protocol 返回 localCreate=true、acceptanceEvidence=true、dispatch=false、subscribe=false。snv_vibe_create 传 deviceId、grantId=local、revision、toolId、projectId、可选 sessionId、modelId、requestId、prompt。仅文本。status、events、cancel 使用三元组与 taskId，events 传 afterSeq，reconcile 可传原 requestId。与远端共用受理、状态和事件格式，未知不重发。
- Codex 仅从本机缓存读取可见 slug，非在线探测。Claude 依赖本机已确认的清单和适配器，沿用提供端审批。Antigravity 只读。启动后同一登录可恢复本机 Codex 路由，升级首次须刷新。模型自身可能联网，不经其他设备。
- 禁止在本机请求失败时回落到远端。旧绑定无此权限。未部署新版时应保留原有远端功能。

## 2.4.0 覆盖规则

配对 v3 的 revision 为每台接收设备独立的不透明版本。即便重复使用相同口令，也必须按 catalog 当前值传入。不能从 grantId 推导。配对变化后清空选择并重新获取目录，不重放旧任务。 下文不一致的授权约束仅适用于旧版。


联调规范，功能以实际返回为准。启动 `snv-mcp --stdio --profile happy`，Windows 受管版从「AI 授权 → Happy · Vibe → 打开 Happy」启动。主进程接收 SNV_HAPPY_SESSION 后立即从进程环境移除，仅传给上级目录的 snv-mcp.exe，禁止传给渲染进程、命令行、配置或日志。缺少 SNV_BINDING 且非实验模式时才可走受管路径。显式 SNV_BINDING 继续走旧绑定，失败不降级。保留以下九个 V1 工具，支持管理的版本另有 [snv_vibe_manage](vibe-crud.md)。MCP initialize、tools/list、tools/call，逐行 JSON-RPC。优先读 result.structuredContent，回退 JSON.parse(result.content[0].text)。不要把目录或历史自动注入模型上下文。

成功与失败外层如下。下文返回仅列 data。每次可带 requestId（字符串，至多 128 字节）。所有时间均为 Unix 毫秒。
```json
{"ok":true,"requestId":"r1","data":{}}
{"ok":false,"requestId":"r2","error":{"code":"AUTH_CHANGED","message":"AUTH_CHANGED","retryable":false}}
```

## 当前实现

- 配对按有向设备对保存。一个有效版本可选多工具，主工具在授权根，附加工具位于 extra 数组。每项有独立的工具、模型、项目、会话和操作白名单。接收设备、提供设备、登录、控制面上限、本机授权及当前连接必须同时有效。撤权、离线或更换 revision 立即清空旧缓存。
- 目录中的 tools[].actions 决定该工具能做什么。顶层 actions 是并集，仅用于概览。单工具旧响应没有工具级 actions 时可回退到顶层。项目、会话和任务 ID 都是不透明字符串。项目 ID 在不同工具之间不可互用。
- Codex 的 model/list、Claude 的 supportedModels 和 ACP initialize 后的 agy models 属于不同证据。available 表示允许尝试。工具支持图像输入不能证明能生成图像。mode=agent 只能通过 create 调用。ACP 暂只列目录，不执行任务。Claude 枚举需要本机逐次确认，新任务和续聊逐次审批，允许续聊时才持久化，不开放原生完整历史。
- 历史仅支持有授权的 Codex 用户及助手文本，单条超过 3000 字符按 part 从零分段，continued=true 表示下一段属于同一条。工具参数、思考与附件不返回。只展示提供者逐条选择的旧会话与该授权创建的新会话。同账号的其他设备不会自动获得此授权。
- Windows 临时联调用 SNV_LAB_ID 定位拒绝外部连接的命名管道，错误时禁止回退到正式客户端。生产绑定不传这个环境变量。[验证和限制](verification/vibe/README.md)。

## 目录
- snv_vibe_catalog 参数 `{}`。每项代表一个已授权设备授权版本。无授权返回空。离线、撤权时清空该项派生目录。仅当 online、model.available 和 actions 均允许时创建。mode=agent 不支持裸 OpenAI 请求。
```json
{"devices":[{"deviceId":"123456789","name":"A","online":true,"grantId":"v2-…","revision":"v2-…","route":"direct","tools":[{"id":"codex","name":"Codex","actions":["titles","create","continue"],"projectCount":1,"models":[{"source":"builtin","id":"example","name":"Example","available":true,"mode":"agent","capabilities":["text"]}]}],"actions":["titles","create","continue"]}]}
```
以下调用均必带三元组 deviceId、grantId、revision。均为字符串，按原值传回。每次编辑轮换授权 ID。工具字段为 toolId，ID 不解析，不以机器名、目录或标题作为标识。

- snv_vibe_projects 三元组 + toolId，选填 cursor、query 字符串。每页最多 5 条，nextCursor 为 null 即结束。仅 projects 支持 toolId="*" 按设备跨工具合并排序，每条返回实际 toolId。使用仅支持具体工具名的 Happy 版本时按工具分别请求。会话、创建和历史必须传具体 toolId。
```json
{"deviceId":"123456789","grantId":"v2-…","revision":"v2-…","toolId":"codex"}
{"items":[{"toolId":"codex","projectId":"p1","name":"demo","path":null,"updatedAt":1797672000000}],"nextCursor":null}
```
- snv_vibe_sessions 同 projects，另必带 projectId。actions 可按会话进一步缩小。
```json
{"items":[{"sessionId":"s1","title":"示例","updatedAt":1797672000000,"actions":["continue"]}],"nextCursor":null}
```

## 任务
- snv_vibe_create 三元组 + toolId、modelId、projectId、prompt、requestId（必填，客户端生成 UUID，重试必须原值原参数）。续聊另传 sessionId。新建省略 sessionId。禁止传命令、密钥、目录、任意端点。
```json
{"deviceId":"123456789","grantId":"v2-…","revision":"v2-…","toolId":"codex","modelId":"example","projectId":"p1","prompt":"你好","requestId":"unique-1"}
{"taskId":"t1","state":"queued","sessionId":null}
```
- snv_vibe_status、snv_vibe_cancel 三元组 + taskId。返回同 create。state 为 queued/running/completed/failed/cancelled/unknown。完成后取 sessionId 续聊。取消不保证已发生的外部操作可撤销。
- snv_vibe_events 三元组 + taskId + afterSeq（非负整数，初始 0），立即返回，空时建议 500–1000ms 后再轮询。按 taskId+seq 去重，处理后推进游标。终态且 more=false 后停止。
```json
{"items":[{"seq":1,"type":"state","state":"running"},{"seq":2,"type":"text","text":"你好"},{"seq":3,"type":"state","state":"completed"}],"state":"completed","sessionId":"s1","more":false}
```
等待审批时 type=progress、stage=awaiting_approval。一次性令牌只在提供端本机可见。90 秒超时或拒绝后记录 denied 并使任务失败，批准记录 approved。收到 image_generation 表示已进入图片生成。未知事件跳过并推进游标。

Codex 文本任务按序发送 progress。codex_init、codex_account、codex_config 分别限 15 秒，codex_resume 或 codex_start 限 45 秒。codex_turn 表示准备发送，不证明已收到回复。前五个阶段超时在 turn/start 之前终止，按顺序对应 CODEX_INIT_TIMEOUT、CODEX_ACCOUNT_TIMEOUT、CODEX_CONFIG_TIMEOUT、CODEX_RESUME_TIMEOUT、CODEX_START_TIMEOUT。任务失败后不重发。审批仍为 90 秒，超时 APPROVAL_TIMEOUT，拒绝 APPROVAL_DENIED。任务总时限 300 秒，届时为 unknown / TASK_TIMEOUT，保持会话互斥。

status、events 顶层和末条 state 事件可带 errorCode。其他公开码有 LOGIN_REQUIRED、UNSUPPORTED、PERMISSION_DENIED、RESPONSE_TOO_LARGE、PROVIDER_FAILED。仅返回白名单码，不传原始异常。旧版无错误码的 denied 无法区分超时与拒绝。更正事件可带 correction=true 和 submitted=false，保留旧事件，按 seq 取最新状态，不自动重新调用。
- snv_vibe_history 三元组 + toolId、projectId、sessionId，选填 cursor。需 history 授权。返回 `{"items":[{"role":"assistant","text":"你好","updatedAt":1797672000000}],"nextCursor":null}`。
- snv_vibe_artifacts 三元组 + taskId。返回 `{"items":[{"artifactId":"a1","name":"output.png","mime":"image/png","size":123}]}`。另传 artifactId 和 offset（字节，起始 0）取块，返回 `{"base64":"…","nextOffset":null}`。禁止直接打开 HTML 或拼接提供端路径。

## Codex 内建生图

只在 ChatGPT 登录、model/list 有可见默认模型且 modelProvider/capabilities/read 明确返回 imageGeneration=true 时列出单独的能力项。模型 ID 是 Vibe 的固定标识，底层使用提供端已列举的默认模型。示例中的 baseModelId 仅演示字段格式。

```json
{"id":"codex:image_generation","source":"builtin","name":"Codex · Image Generation","baseModelId":"example","mode":"agent","available":true,"capabilities":["image"],"requiresApproval":true,"evidence":"modelProvider/capabilities/read"}
```

接收端只在授权目录同时含该项与 create 时展示生图操作。每次新建，不传 sessionId。调用示例为

```json
{"deviceId":"123456789","grantId":"v2-…","revision":"v2-…","toolId":"codex","modelId":"codex:image_generation","projectId":"p1","prompt":"一把蓝色陶瓷茶壶","requestId":"image-unique-1"}
```

每次由提供端人工审批。审批后重查能力，使用空临时目录、独立只读临时线程、关闭外部工具、命令与网络工具。文本路径保持 features.image_generation=false。只接受同线程同轮次 item/completed 的 imageGeneration、成功状态、无 failure、无输入图、可解码的单张内联 PNG 和成功的 turn/completed。只有 fileId、savedPath、链接或文字时不能作为成品。没有按路径取图的后备操作。旧独立媒体授权、视频和本地模型均不执行。

```json
{"type":"artifact","seq":6,"artifactId":"a1","name":"output.png","mime":"image/png","size":86214}
```

任务完成后按 taskId 查询产物列表，再按 nextOffset 分块读取。单张不超过 16 MiB，块大小至多 48 KiB。拒绝越界、跨任务或已撤权的请求。接收端应校验总大小及格式，不执行 HTML 或脚本。

## SDK 隔离失败

Claude 适配器只接收通过提供端策略核验的单轮。SDK 初始化时 tools、mcp_servers 必须是明确的空数组，plugins 仅接受[规范](规范/MCP与AI自动化规范.md)限定的官方安全与隐私组合或其他运行时的空数组。文本在成功终态后释放。收到异常插件、工具、MCP 或无法确认隔离时，分别返回 CLAUDE_PLUGINS_ACTIVE、CLAUDE_TOOLS_ACTIVE、CLAUDE_MCP_ACTIVE、CLAUDE_ISOLATION_UNVERIFIED。事件在终态 failed 之前记录，不传插件名称与内容。初始化消息可能晚于任务提交，拒绝回传无法证明供应商尚未执行。收到错误后不要自动重试。

```json
{"items":[{"seq":4,"type":"error","code":"CLAUDE_PLUGINS_ACTIVE","retryable":false},{"seq":5,"type":"state","state":"failed"}],"state":"failed","more":false}
```

消费方应先展示具体错误，再展示任务终态。提供端本机同步显示[隔离检查提示](verification/vibe/isolation.png)。应用重启或提供端关闭后不保留界面通知，任务事件按原有授权控制。

## 错误
INVALID_ARGUMENT、BINDING_REQUIRED、CLIENT_NOT_RUNNING、LOGIN_REQUIRED、MCP_DISABLED、DEVICE_UNAVAILABLE、AUTH_CHANGED、PERMISSION_DENIED、UNSUPPORTED、SESSION_BUSY、OUTCOME_UNKNOWN、IDEMPOTENCY_CONFLICT。未支持的操作必须返回错误，不模拟成功。权限错误立即清空相关缓存。连接失败不自动切中继。结果未知仅允许同 requestId 原样核对，不新建请求。

### 同账号 Claude 文本策略

catalog 的 tools[].models[] 中 mode=agent、capabilities=["text"]、available=true、textApproval=owner_auto 仅表示当前同账号授权内普通文本 create 可省略逐轮确认。若存在 projectIds 则须包含目标项目。续聊传 sessionId，协作仍通过 create。口令、离线或旧包缺字段保留审核。请求不得传策略字段。服务端按实时授权判定并记录 approved / source=owner_auto。

### 2026-12-20 文稿和初始化

Mac Codex 在提交前进入 codex_directory，8 秒内无法获取当前目录则以 PROJECT_DIRECTORY_BLOCKED 失败，核对提供端文件夹权限。CLAUDE_ISOLATION_UNVERIFIED 禁止回传，不能推断未推理或自动重发。

## 2026-12-20 受管 Happy 0.3.0

[项目快照及热续聊](vibe-v3.md) 覆盖旧的自动重扫、会话许可与发送规则。未声明能力时不得推断支持，未知投递不得重试。

2026-12-21　文本模型可声明 supportedReasoningEfforts:string[]。snv_vibe_create 和 snv_vibe_dispatch 可选 reasoningEffort，缺失或空列表不允许选择。显式参数仅支持相应新提供端。见 vibe-v3.md。

### 2026-12-22 Codex 项目技能

项目页 projects.items[].skills 可选，示例 [{"name":"demo"}]，每项仅返回名称，按名称排序最多 256 项。缺失或空数组时不展示候选。create 和 dispatch 可传 skillName，格式为 ^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$，不含 / 前缀，仍需非空 prompt。技能名参与幂等校验，运行中技能提及排队，不走纯文本 steer。非法参数 INVALID_ARGUMENT，口令调用 PERMISSION_DENIED，不支持的执行器 UNSUPPORTED。已受理后技能复核失败以 SKILL_UNAVAILABLE 终止，不降级为普通文本，不自动重发。

仅本机及提供端确认同账号、可执行的 Codex 文本项目开放。客户端不得自报授权或指定技能路径。只接受对应目录唯一、已启用、无工具依赖且 scope 为 user、repo、system 或 admin 的技能。运行时 features.plugins=false，带 pluginId 或未知来源的项不开放。Claude 保持隔离。技能沿用只读沙箱、禁网络和现有审批。

### 2026-12-22 原生 Agent（同主题旧条款由此替代）

首次目录或用户手动刷新时，projects.items[].agentCapabilities 返回 autoSelect、skills、plugins、tools、mcpServers。仅展示安全名称及可选 pluginId、enabled，不传目录中的技能文件路径、指令正文、工具参数、原始结果或凭据。原 items[].skills 为兼容字段。优先使用 agentCapabilities，缺少能力信号时不能推断 Agent 可用。按 nextCursor 分页，响应过大时每页可少于五个项目，单项目截断标记 partial。普通发送不增加跨机预检。

create 和 dispatch 可选 executionMode=agent 或 text。显式 skillName 与 toolName 互斥，要求非空 prompt。名称为一段或以冒号连接的两段，每段匹配 [A-Za-z0-9][A-Za-z0-9._-]{0,99}。选择名称隐含 agent，与显式 text 冲突。旧提供端不认识 create_agent / dispatch_agent 时拒绝，不回退为普通文本。缺省无选择的旧调用仍走受限模式。requireOwnerAuto 仍校验提供端同账号策略，口令调用不传此条件。技能、工具和执行模式参与幂等，忙碌时排队，不套用纯文本修正。

progress 复用原任务事件序号，stage 包括 skill.selected、tool.started、tool.completed、tool.failed，附 name 和 toolCallId。skill.selected 仅表示指定技能。显式工具依赖模型产生参数，仅对应原生工具成功结果可确认，未调用返回 TOOL_NOT_CALLED。不可用返回 SKILL_UNAVAILABLE、TOOL_UNAVAILABLE。重连按序补读，不重发执行。

2026-12-22 · 受管助手在本地 schema 校验拒绝 create / dispatch 时，返回 INVALID_ARGUMENT、原业务 requestId 和 acceptance=rejected。只有明确未进入 IPC 的本次校验失败可用此标志，通信未知不改判、不自动重试。原生入口仅提交显式业务字段，禁止透传界面 choices 等状态。新旧助手 --fake 离线对照均接受 executionMode=agent 与 skillName=pdf:pdf 组合，附加 choices 旧版误标 unknown，新版为 rejected。助手单测 2 项通过。
