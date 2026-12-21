# SNV V2 联调契约

沿用 snv-mcp --stdio --profile happy 和 V1 structuredContent。所有方法名加 snv_vibe_ 前缀。所有请求都带 deviceId、grantId、revision、toolId（均为字符串，原值透传）。projectId 仍是 SNV 原生项目，workspaceId 是 Happy 远程项目，memberId 是目标成员。可选字段不用时省略。以 capabilities 实测为准，V1 无该方法只保留目录、普通会话和 events，写请求超时禁止降级重发。

|方法|附加参数|data 示例|
|---|---|---|
|capabilities|无|{"version":2,"subscribe":true,"queue":true,"steer":false,"independent":true,"precreate":false,"attachments":false,"cancel":true}|
|session_open|projectId,workspaceId,memberId,requestId,mode="independent"，可选 chiefMemberId|{"sessionRef":"s","sessionRevision":1,"pending":true}|
|session_bind|同上但带 sessionId，mode="existing" 或 "shared"；shared 必须 confirmShared=true。mode="inspect" 只返回同一连接接收方内可比较的 identityKey，用于迁移分组|{"sessionRef":"s","sessionRevision":1,"sessionId":"opaque","pending":false}|
|dispatch|projectId,workspaceId,memberId,sessionRef,sessionRevision,modelId,requestId,dispatchId,prompt，intent="message" 或 "mention" 或 "enqueue"，可选 fromMemberId,parentDispatchId,attachmentRefs（仅空数组）|{"taskId":"t","dispatchId":"d","state":"accepted","seq":1}|
|reconcile|taskId 或原 requestId|{"taskId":"t","state":"running","phase":"submitted","turnId":"u","seq":4}|
|subscribe|taskId,afterSeq 从 0 开始，可传 subscriptionId 自定唯一字符串，unsubscribe=true 结束|{"subscriptionId":"sub","taskId":"t"}|
|snapshot|taskId,afterSeq 默认 0|同 events，附 baseSeq 最大已落盘序号，按 more 分页补至基准|
|queue|workspaceId,sessionRef,action="list"，撤回 action="withdraw" 带 taskId,requestId,queueRevision|{"items":[],"queueRevision":1}|
|decide|workspaceId,sessionRef,sessionRevision,memberId,chiefMemberId,taskId,requestId,decisionId,targetTurnId,action="enqueue" 或 "steer"|同 reconcile，过期 DECISION_STALE|

首次独立会话待初始化，首轮获批才创建。旧共享成员各自独立 open，不传旧 sessionId，不复制内容。existing 冲突 SESSION_CONFLICT。能力关闭时不可模拟修正。任务仍可用 V1 status/events/cancel，订阅通过 MCP 标准 notifications/message，params.level=info，params.logger=snv.vibe，params.data 为下例。主进程可自定订阅编号提前注册，按 taskId+seq 连续去重，断线重新订阅。终态或失权自动结束。未确认交付只 reconcile，不跨授权重发。

```json
{"subscriptionId":"sub","taskId":"t","items":[{"seq":1,"type":"state","state":"accepted"}],"more":false,"state":"accepted"}
```

state 为 accepted、awaiting_decision、queued、running、completed、failed、cancelled、unknown。progress.stage 传 preparing、codex_init、codex_account、codex_config、codex_resume 或 codex_start、submitting、submitted 及 V1 审批阶段。等待决定的 state 事件带 decisionId,targetTurnId,remainingMs=10000。超时排队 reason=CHIEF_TIMEOUT。错误沿用 error.code / errorCode。AUTH_CHANGED 清屏停止订阅，NOT_FOUND 不代表已确认未提交。
## 2.4.0 联调记录及限制

- Windows 受管 Happy 0.2.0 包指纹 f864a55ddd89fb894d194359a312832bea0309fc57080b5595bd98f9f21ea93f。主程序、MCP 与目录启动后复核一致。Mac arm64 同版本为本地签名，安装后二进制与签名包一致。未发布生产更新。
- 现阶段 dispatch 仅支持 Codex 文本，原生项目普通聊天沿用 V1。独立绑定首次发送才创建新线程，不导入旧内容。运行时按原生协议是否含 turn/steer 和审批约束决定 steer。修正 progress 依次为 steer_requested、submitting、steer_accepted。只在原生响应 turnId 对应时确认采纳，不能解释为原任务已完成。取消已提交任务时可能得到 unknown，禁止自动改派。
- 每个订阅使用独立的认证 IPC 管道，经现有 QUIC 反复等待最多约 3 秒取下一页，非持续单一服务端推流。最多 16 个订阅。先注册本机监听再调用，断线后由 Happy 按已保存的最后连续游标重订。旧任务无完整轮次账本，snapshot 仅是任务投影与事件分页。禁止将单次空页当作完成。
- 当前队列不持久化待执行的提示正文。提供端进程退出后在途任务转 unknown，保留账本供人工核对，不自动重建队列或继续执行。提交回执丢失后只返回账本证据，未证明原生结果时不重发。工具主动占用依据 thread/read 的状态，不能锁住独立运行的原生客户端。当前全局任务并发上限 10，执行总预算仍为 300 秒，测试时注意等待时间。
- 授权范围仍以 SNV 为准。远程协作成员关联、用户显式共享确认、Chief 身份以及迁移标记由受管 Happy 保存并校验。V2 仅拦截已绑定且同接收方的旧版原生会话写入。旧二进制回退前应先禁用协作写入，旧程序无法执行新保护。独立绑定不等于工作目录隔离。
- Windows 18 个提供端用例通过，包括 100 次相同请求复用一次审批、队列撤回、截止后迟到判断、跨接收方和旧写入拒绝。正式 Windows MCP 绑定正反例及 19 工具清单通过。隔离 Windows 临时项目真实 Codex 双轮同会话，13 与 11 个连续事件，复用进程。正式 Windows 至 Mac 临时项目 V1 首轮初始化至完成 3552 毫秒，原生 turn/start 至首段文字 2467 毫秒。第二轮原生 turn/start 至完成 2780 毫秒，复核两轮共用同一原生进程和会话，第二轮没有重新初始化或恢复。单次提供端时间不能代表端到端 P95。
- 仍需单独验证真实忙碌修正、双端重启后的在途核对、正式项目迁移、压力和故障注入。未用 Claude 做测试。


### 2026-12-20 正式临时项目复核

- 优化前两轮 V2 共用原生会话及进程，分别有 13、11 个连续事件。首轮恢复 33 毫秒，两轮从 turn/start 至完成分别 3723、2477 毫秒。Windows 从 capabilities 到 dispatch 的间隔分别约 38、21 秒，包含多次调用和调用方等待。
- Windows 2.4.0 配套 Happy 0.2.1 已启动，提供端 19 项、安装版绑定及工具清单测试通过。按 happy_rpc_ms 分开观察管道等待和服务耗时，另在 Happy 记录请求往返及调用间空档。对端离线时的定时刷新不能用于推算在线派发耗时。
