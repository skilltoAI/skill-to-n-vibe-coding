# Happy 与 SNV 项目授权及热续聊（实施契约）

- snv_vibe_presence({}) 仅访问接收端已登录的本地设备状态。返回 {accountKey,selfDeviceId,devices:[{deviceId,name,grantId,revision,online,route}]}。accountKey 为不透明账号设备分区。离线和缺少授权不同，名单失效时禁止读旧缓存。控制面尚未就绪返回 DEVICE_UNAVAILABLE。只轮询 presence，不轮询 catalog。
- snv_vibe_catalog({deviceId,grantId,revision,refresh:"initial"|"manual"}) 返回 {devices:[{...原字段,catalogRevision,tools:[{id,models,actions,protocol}]}]}。本机用 {local:true,refresh}。首次或手动同步后 projects 和 sessions 按原参数和 cursor 取全，加 catalogRevision（本机可省）。中途失败丢弃暂存。无 refresh 的远端 catalog 仅读已有快照。缓存分区不可包含 revision。首次失败不自动重试。
- tools[].protocol={version:2,fastDispatch,dispatch,subscribe,eventStream,conditionalCreate,acceptanceEvidence,queue,steer}。Codex 已绑定直接 dispatch。Claude 普通文本 create 增 requireOwnerAuto:true，服务端当前无法免审时 OWNER_AUTO_REQUIRED，不能重投。会话行不提供 actions，取项目 actions。跨项目协作关系由 Happy 管理。
- create/dispatch 成功 data 含 {acceptance:"accepted",requestId,taskId,state,acceptedAt,seq}，毫秒时间。错误 error 含 {code,acceptance:"rejected"|"unknown",requestId}。缺证据按 unknown；只核对不重发。reconcile 仍按 requestId。收到 AUTH_CHANGED 即停止读取。
- subscribe 保持 subscriptionId,taskId,afterSeq，增加 eventStream:true 选择持续流；通知仍走 snv.vibe，items[].seq 连续，空心跳不改变游标。断线按最后连续游标重订，缺页 snapshot。旧端无能力时不向其发送新字段。


## 分页和管理

远端 tools[].operations 与 projects.items[].operations 按工具支持和授权返回子集。Codex 候选为 project.register、project.update、project.unshare、project.folders、session.hide、session.rename、session.archive、session.archived、session.restore、desktop.attachSession。无永久删除。项目和会话行 version 是字符串，缺省初值 "1"，用于管理操作乐观并发，与 sessionRevision 和 catalogRevision 独立。无需逐条查询 capabilities。

本机 catalog 参数为 {local:true,refresh:"initial"} 或 {local:true,refresh:"manual"}。分页沿用设备、grantId:"local"、revision、toolId、cursor 及适用的 projectId，返回 {items,nextCursor,partial,local:true,readOnly:true}。每页五条，nextCursor 为字符串或 null。本机不提供管理操作。当前登录会话内复用内存快照，失效提示手动刷新。单个索引查询最多十万行，超限返回 INCOMPLETE_INDEX。持续流空闲约三秒发送一次空页，不承诺断网时限。


## 2026-12-20 验收方法

- 在隔离控制服务执行 snapshot_hot_dispatch_and_stream。预置一条模拟路由，按传输类型各发 100 次 dispatch，收到持久回执后拒绝模拟审批，验证无模型调用、序号连续、空心跳和断开后重订。两轮直连/中继回环受理 P95 为 8.94/11.94 和 4.89/7.75 毫秒，空心跳为 3712/3723 毫秒。
- 两机传输探针使用测试控制端 two_host_transport_probe 与 network 示例 snv_probe。通过 SNV_PRIVATE_LAB 指定仅当前用户可访问的目录，SNV_PROBE_BIND 指定测试网卡 IPv4 和端口 0，SNV_PROBE_ROUTE 为 direct 或 relay。临时票据经已鉴权通道送到对端私有临时文件，读取即清除，禁止提交或输出。对端参数为票据路径、预期协调端 IP。仅响应编号和合成事件，无推理、无文件权限、无生产账号。测试结束关闭通道。测试控制端与发起方同机，中继首段 RTT 不等于端到端 RTT。
- 双机同一时间窗各 100 次。直连冷建连 2507 ms，中位 289.10 ms，P95 324.87 ms。中继冷建连 2271 ms，中位 288.79 ms，P95 325.12 ms。两路订阅在第 2 条中断后均恢复至第 4 条，30 秒空闲后分别 287.66、286.50 ms。测试网卡底层使用 Tailscale 转发，不能表述为公网打洞直通或正式付费中继性能。
- 正式受管 Happy 0.3.0 与 MC-031 临时 Codex 双轮，受理服务耗时 130、115 ms，同一原生会话，两次完成。续聊未观察到枚举。该数字不包含 UI 渲染与全部模型耗时。Windows 父进程验证回归见 scripts/check-happy-stdio.mjs。无效身份只验证及时拒绝，不能替代正式入口。


## 双机复测与兼容性边界

| 提供端与 SNV 线路 | 成功 RPC | 中位 ms | P95 ms | 发起端 QUIC RTT ms |
|---|---:|---:|---:|---:|
| 原 2.4.0 传输源码直连 | 100/100 | 282.37 | 320.15 | 281.29 |
| 原 2.4.0 传输源码中继 | 100/100 | 285.09 | 361.57 | 1.96 |
| 新 2.4.0 直连第一组 | 100/100 | 289.10 | 324.87 | 295.72 |
| 新 2.4.0 中继第一组 | 100/100 | 288.79 | 325.12 | 1.87 |
| 新 2.4.0 直连第二组 | 100/100 | 285.11 | 337.45 | 285.36 |
| 新 2.4.0 中继第二组 | 100/100 | 285.17 | 352.69 | 1.58 |

- 旧、新提供端使用各自网络库，Windows 测试端单次 call 源码一致。测试每次在已鉴权连接上顺序开双向流发送编号并验证回显，未经过真实任务受理或模型。独立控制服务与发起端同机，因此中继列的 RTT 只有第一跳。单次采样 RTT 不能直接从 P95 相减推导双方业务开销。
- 旧版直连另有三次握手超时，均发生在采样前。调整一次性票据交接时序让提供端先启动后建连成功。不得隐去冷启动失败或据此宣称某版性能胜出。新版两组直连、中继建连均成功。305 秒空闲后首包 272.63/274.48 ms。第二组中断订阅后，从 afterSeq=2 补至 4 用时 474.64/473.01 ms，含每事件 100 ms 模拟延时，无缺失或重复。没有模拟整个网络离线或重启正在推理的进程。
- 旧 Happy 0.2.2 的真实 bridge 对新版 MCP --fake 通过 catalog、projects、sessions 三项请求格式验证。没有替换正式安装、没有跑旧版本的真实写入，旧包缺少刷新参数不能自动建新快照。受管指纹不匹配时禁止启动。正式 Happy 0.3.1 手动同步本机与远端成功，双端 SNV 保持 2.4.0。


## Happy 0.3.2 与 Claude 初始化复核

- Windows 受管包完整目录 SHA256 为 d4efbd2b2fabba19d0197a586ec1e42733be0a1eea22b0e4eab1a3950e97d20b。Windows 本机安装及生产目录指纹已验证，Codex 重启后 @ID 派发为 124 ms。该 Windows 构建早于本次提供端 Claude 终态修复。
- 20:48 的临时任务已命中 owner_auto，原生临时会话有 API 请求与助手用量元数据。SDK 会先接收输入再产生初始化事件。发生隔离拦截时只说明禁止回传，切勿假定未执行或重发。未读回复正文。
- Mac 独立空目录共 7 次短文本 Haiku 验证，均非原任务重放。旧代码拦截了带 event 字段的 ui_invalidate。修复后系统程序报告 5 个内建插件。仅在测试进程中调整启动参数，正常模式仍有内建安全插件，最小模式达到零插件时未取得成功响应。SDK 自带程序同样报告内建插件。未更改用户配置，未放行插件，未改用外部接口。尝试次数不代表成功推理数。后续只在可核实无插件、无工具、无 MCP 且订阅可用时恢复真机双轮验收。


## 2026-12-20 21:02 正式环境复核（Windows 时间，UTC+8）

- MC-031 在线，控制端确认归属为本人账号。Mac 运行 /Applications/skillto-n-vibe.app/Contents/MacOS/skillto-n-vibe，版本 2.4.0，PID 28014。codesign --verify --deep --strict 通过。主程序与 snv-mcp 分别与本次构建 ZIP 逐项比对一致。主程序 SHA256 为 57bced8b87f3277bd011171925d5faff3c3a9e3dad9091fbe113c038aa8a7527，助手为 5a7f7f488b6fbc4af5af883743ab288cedaa6fc05504f204545e0d1501d8aeb9。正式目录中 Claude 适配器文件与构建源码逐字节一致。
- 同账号有向设备对与提供端私有文本策略、目录授权标识匹配。受管 Happy 0.3.2 有连续 presence 成功记录，正式 Codex 续聊的 dispatch 成功且有订阅记录，提供端终态 completed。接收端 IPC 排队 0 ms、服务 541 ms，提供端受理至完成约 5 秒。此为单次观测，不证明期间从未断线。
- 21:03:15 再次核实相同正式进程和签名后，仅通过该应用托管的临时终端检查一次 ~/Documents。隔离子进程只尝试只读打开目录并读取目录自身元数据，不枚举子项。6 秒内没有成功或 errno 返回，6006 ms 后结束检查，临时终端已关闭。结果为超时，未收到 EACCES 或 EPERM，不能判定系统拒绝或确认权限已恢复。未读取业务会话、未新增推理或重发任务。
- 尚未验证可同时保留原订阅、零插件、零工具且不关闭安全插件的官方路径。本次不改变隔离策略。


### 2026-12-20 Claude 内建组件复核

- MC-031 的 CLI 2.1.346 通过 Apple 代码签名验证。CLI SHA-256 为 65f4f3b6c732e4207d2aec33a56242f7d56174de531c76ac7ac5af402dc62136，SDK 0.3.353 入口为 a6db9677d0a8a90e454565944644b2b6f1ae039a765d357157bcbf2be24abb58。初始化回执不证明插件来源。实际 init 同时检查两个精确登记项，见 [MCP 规范](规范/MCP与AI自动化规范.md)。
- 本轮独立空目录 4 次初始化诊断，均在旧插件检查处阻断，不把它们计为未推理。随后候选适配器独立空目录 Haiku 新建和续聊各一次，两次均 completed，回复匹配且原生会话一致。未查询 supportedModels，未重发旧任务。验证只覆盖适配器，Happy 受管入口需另验。
- Mac Rust 核心 24 项、Mac 和 Windows Node 各 5 组通过。Mac 2.4.0 候选主程序 SHA-256 为 231e42ab87713495f1da546b7ec827e8e8f0f10783cfb5a1a488cabf89aad7ff，适配器为 e387618eb7670249984281f4c64c8a2be644ddc4e91eba8c981c02c37612a3b0。正式切换前备份应用与适配器，任务均已终态。Windows 未切换。

### 2026-12-21 同账号模型清单与 Happy 0.3.4

MC-031 通过正式适配器在独立目录执行一次 supportedModels，返回 default (Default recommended)、opus、fable、sonnet、haiku。Default 是选择器。既有同账号设备对的模型回执已备份、按 0600 替换并回读一致。原生项目不受旧临时工作区 Haiku 限制。未发推理，不保证每项当前配额或实际生成成功。未调整口令与其他接收设备。

Mac 隔离构建通过 owner_models 两项及核心 owner 两项，覆盖五项写入、缩减、重复、错误来源、权限、不同设备和所有者免审。现有 Mac 进程运行 2.4.0，读取更新后的私有清单。本次未向 Mac 安装后续手动查询持久化代码。Windows 0.3.4 目录和 ZIP 内容指纹均为 fcbb2d5eabcca01737cd597afdbe3a16872fcb51f06c6dbad548457f8d821311。

Windows 配套 NSIS 构建成功，核对主程序嵌入指纹、安装目录及旧版回退包，已从 AI 授权启动正式 Happy。未发聊天消息，未逐一测试模型生成。

### 2026-12-21 本机原生协作

Windows 2.4.0 配套 Happy 0.3.5，目录、ZIP 和安装指纹一致。受管窗口已启动。local_catalog 三项通过，覆盖分页、登录隔离、模型过滤、冷启动路由、临时目录无模型受理和核对。未调用模型或操作业务会话。首次升级须手动刷新，Claude 依赖本机适配器与本次登录确认，Antigravity 只读。实际对话与界面刷新由 Happy 另验。

2026-12-21　双端 2.4.0 共用受管本机 IPC、项目会话目录、模型候选和任务接口。提供端的定向免审、订阅、已安装工具与 OS 权限仍按设备独立生效。GitHub 源码不包含外部 Happy 发行包、运行数据或个人授权记录。

2026-12-21　推理强度来自 Codex model/list.supportedReasoningEfforts[].reasoningEffort、本机缓存 supported_reasoning_levels[].effort 或 Claude SDK supportedEffortLevels。Happy 使用模型列表 supportedReasoningEfforts:string[]，create / dispatch 可传 reasoningEffort:string。省略表示沿用原生行为，可能继承会话强度。设备通道显式参数用 create_effort / dispatch_effort，旧端拒绝，禁止去参重投。Codex 使用 turn/start.effort，Claude 使用 options.effort。旧快照需按需刷新，Claude 需提供端单独确认枚举。未验证实际供应商生效或额度。

2026-12-21 Windows 2.4.0 配套 Happy 0.3.6，冻结、归档及安装目录指纹一致，受管启动已确认，回退 0.3.5。Windows 核心 24 项、MCP 1 项、桌面专项 4 项、适配器 6 组通过。Mac 核心 25 项，适配器 6 组通过。MC-031 正式运行包签名校验与适配器比对通过，同账号在线。一次 supportedModels 返回 default、opus、fable、sonnet、haiku，均声明 low、medium、high、xhigh、max，已核对原有模型集合并更新同账号快照。未运行真实推理，档位实际效果未验。

- 2026-12-21 Windows Codex 目录与执行。优先识别用户安装的 Programs/Codex/bin/codex.exe（独立安装优先级不变）。使用 getAuthStatus，includeToken 与 refreshToken 均为 false，仅明确 chatgpt 可执行。仅方法不存在时回退 account/read。工具 modelDiscoveryError 报告发现异常，模型 availabilityError 标明登录缺失或未确认，均不返回原始错误或账户资料。任务仍复核项目、模型及登录。win-mac 只读诊断复现 account/read 工作区错误，getAuthStatus 成功，model/list 可见 12 项，核心 25 项通过。未验证真实推理。

### 2026-12-22 Codex 项目技能（历史方案，已由下节原生 Agent 替代）

项目页 projects.items[].skills 可选，示例 [{"name":"demo"}]，每项仅返回名称，按名称排序最多 256 项。缺失或空数组时不展示候选。create 和 dispatch 可传 skillName，格式为 ^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$，不含 / 前缀，仍需非空 prompt。技能名参与幂等校验，运行中技能提及排队，不走纯文本 steer。非法参数 INVALID_ARGUMENT，口令调用 PERMISSION_DENIED，不支持的执行器 UNSUPPORTED。已受理后技能复核失败以 SKILL_UNAVAILABLE 终止，不降级为普通文本，不自动重发。

仅本机及提供端确认同账号、可执行的 Codex 文本项目开放。客户端不得自报授权或指定技能路径。只接受对应目录唯一、已启用、无工具依赖且 scope 为 user、repo、system 或 admin 的技能。运行时 features.plugins=false，带 pluginId 或未知来源的项不开放。Claude 保持隔离。技能沿用只读沙箱、禁网络和现有审批。

项目分页时按页批量查询提供端本机 skills/list，失败保留项目并返回空候选。普通发送不增加查询。显式选择后在执行端原生进程按项目强制刷新复核，以 type=skill、name 和本地 path 配合文本输入 turn/start。技能路径、说明、正文及原始错误不进目录。远端使用 create_skill、dispatch_skill 防止旧提供端忽略字段，旧快照不补猜能力。

### 2026-12-22 原生 Agent（同主题旧条款由此替代）

首次目录或用户手动刷新时，projects.items[].agentCapabilities 返回 autoSelect、skills、plugins、tools、mcpServers。仅展示安全名称及可选 pluginId、enabled，不传目录中的技能文件路径、指令正文、工具参数、原始结果或凭据。原 items[].skills 为兼容字段。优先使用 agentCapabilities，缺少能力信号时不能推断 Agent 可用。按 nextCursor 分页，响应过大时每页可少于五个项目，单项目截断标记 partial。普通发送不增加跨机预检。

create 和 dispatch 可选 executionMode=agent 或 text。显式 skillName 与 toolName 互斥，要求非空 prompt。名称为一段或以冒号连接的两段，每段匹配 [A-Za-z0-9][A-Za-z0-9._-]{0,99}。选择名称隐含 agent，与显式 text 冲突。旧提供端不认识 create_agent / dispatch_agent 时拒绝，不回退为普通文本。缺省无选择的旧调用仍走受限模式。requireOwnerAuto 仍校验提供端同账号策略，口令调用不传此条件。技能、工具和执行模式参与幂等，忙碌时排队，不套用纯文本修正。

progress 复用原任务事件序号，stage 包括 skill.selected、tool.started、tool.completed、tool.failed，附 name 和 toolCallId。skill.selected 仅表示指定技能。显式工具依赖模型产生参数，仅对应原生工具成功结果可确认，未调用返回 TOOL_NOT_CALLED。不可用返回 SKILL_UNAVAILABLE、TOOL_UNAVAILABLE。重连按序补读，不重发执行。

Codex 使用目标 cwd 的 App Server，复核 skills/list、mcpServerStatus/list 和登录状态，显式技能采用原生 skill 输入。原生模式与受限文本分开复用进程。Claude 使用官方 SDK 的 supportedCommands、mcpServerStatus 和系统内原有配置，显式技能使用 /名称，工具只接受已连接服务。枚举和显式工具复核时短暂等待 pending，禁用和未授权项不代为放行。纯文本保留 CLAUDE_PLUGINS_ACTIVE 等检查。原生审批无法交互时拒绝，禁止自动同意。插件列表由可用技能命名空间推导，不是市场安装清单。

### 2026-12-22 Agent 受管版实测

- Windows 本机在空白临时目录创建 snv-color-test。原生 skills/list 同时返回 353 项及 4 条解析错误，改为按路径排除错误记录。项目快照得到 310 项技能和 397 个工具。Codex gpt-6-luna 显式及自主选择返回 LILAC。自主调用第一次断言把过程说明拼进答案导致误判，核对临时原生记录并修正断言后再次通过。
- 单独验证 Codex 工具指名。仅测试进程传入本地无副作用 MCP snvfixture:color，工具数量增加一项。实际任务返回 COBALT，收到原生 tool.completed 并复读相同事件页。此为提供端测试，不代表 Happy 跨机验收。
- Mac 临时 Claude 项目由 Haiku 显式及自主选择 snv-echo，均返回 AMBER。临时 MCP 刚启动时为 pending，首次读取为空，1.5 秒后变为 connected。适配器改为最多等 3 秒。未取得原生授权时工具失败并返回 TOOL_NOT_CALLED，仅在独立测试目录声明允许该测试工具后成功返回 COBALT。正式适配器自主调用亦返回 COBALT。没有修改账号及原业务项目设置。
- Mac /Applications/skillto-n-vibe.app 2.4.1 经 codesign --verify --deep --strict 验证，采用临时签名。主程序 SHA-256 34e4495ca2167b8c6f54c288e72448b36cbfdfdf099219d260505b79fa1b0279，助手 3237caab4ea0395be1e713bf4bc1463f4e12e7e5f78dab9731e48a8f0ddc483d，适配器 2880c140f112eca1fe5ed47ef88eef6fed8f57dc55eefd151be56085de08a8a3。回退时应配对恢复旧 app 和旧适配器并检查系统授权。
- 验证限制。未逐一实测每种第三方插件。插件目录按技能命名空间推导。显式工具来自已连接 MCP，不能将模型自主可用的所有内建命令都视作显式可选。声明外部工具依赖的 Codex 技能不列入显式候选。只重放事件，不重放可能已执行的操作。

2026-12-22 · 2.4.1 受管目录并发与 Claude 条件受理。原本机 projects 排队 21655 ms、处理 15495 ms，超过 25 秒。受管助手为本机目录独立分配管道，远端目录借用空闲管道，保留逐次身份和消息校验，禁止重投。Mac 将 create_agent 和 create_skill 纳入同账号策略匹配，仍核对提供端、接收端及授权，保留 requireOwnerAuto。旧口令不获得同账号身份。助手 2 项测试通过，正式三机并发耗时和 Mac 切换后回归待复核。

2026-12-22 · 2.4.1 本机 Codex 目录优化。受管本机 projects 同一快照使用独立临时目录中的只读发现进程。原生 config/read 含层信息的摘要一致时复用工具清单，skills/list 批量发送工作目录并逐项精确匹配，目录有差异或无法验证的项目仍走逐项目探测。缓存键包含刷新代号、可执行文件及项目路径，最多缓存 256 项。新刷新切换代号，旧页不得写回。执行时单独按原生项目复核，不复用扫描进程。无远端协议变更。30 个核心测试通过，2 个按需测试默认跳过。额外手动运行六个临时项目的无推理探针，两次均通过隔离及刷新删除验证。正式全目录计时待切换。

受管助手分流后、目录进程复用前，本机 32 次 projects、326 次 sessions 返回 OK。六项目探针第二轮首批 5 项 11.498 秒，后续 1 项 894 毫秒，同页复读 1.21 毫秒，新快照首项 12.443 秒，技能 390 降为 389，工具 397。win-mac 13:28 请求 TOOL_NOT_CALLED，另一次 13:30 请求记录两对 search_plugins 开始和成功事件，137 秒后完成。未重投。

2026-12-22 本机 Windows 2.4.1 目录复用版已切换。正式 EXE SHA256 18A22280E7321072C050DC1B960A7A7E3B5E429E21EF29DF111A64928DE21F2A，未签名 NSIS SHA256 7C4060DE4F099AFC62D8CC92516655F246232A27435D68F9B7DC4E029263A950。切换前确认无在途任务及活动终端，保留原程序和助手。受管 Happy 0.3.12 重启后连续两次 presence 成功，正式手动全量刷新耗时待验。

2026-12-22 · 受管助手在本地 schema 校验拒绝 create / dispatch 时，返回 INVALID_ARGUMENT、原业务 requestId 和 acceptance=rejected。只有明确未进入 IPC 的本次校验失败可用此标志，通信未知不改判、不自动重试。原生入口仅提交显式业务字段，禁止透传界面 choices 等状态。新旧助手 --fake 离线对照均接受 executionMode=agent 与 skillName=pdf:pdf 组合，附加 choices 旧版误标 unknown，新版为 rejected。助手单测 2 项通过。

2026-12-22 Windows 2.4.1 配套 Happy 0.3.13 已在本机切换。发行目录 SHA256 c4e3c2a366e0fa473930a6646e11cfec86914f9ed35490cdbfc888a885408532，未签名 NSIS SHA256 9844B97B1CC3E36FE7646EBA97CF949A1C3EDEC0A4977E5364B843CAAB0D2506。保留 0.3.12 及配套 EXE、MCP 回退。正式入口启动后连续三次 presence 成功，原生新会话实际提交待独立验证。未重放历史请求。

### 2026-12-22 双端同账号策略

提供端 vibe-claude 目录下的 owner-models.json 和 owner-text.json 只接受本机预置记录。Windows 以当前用户 DPAPI 分用途保护二进制记录，拒绝明文、重解析点及用途混用。macOS 仍要求当前用户所有的私有普通文件。更新模型前复核已有绑定与清单，写入前复读原记录并以同目录文件替换。缺少记录时不创建。仅供 macOS 的历史临时目录登记不参与正式设备授权。系统许可与原生工具安装状态按所在设备独立判断。
