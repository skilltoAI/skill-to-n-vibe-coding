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
