# MCP 与 AI 自动化规范

## 2.4.1 · 网络升级配套

桌面与捆绑 snv-mcp 的清单和锁文件采用同一版本 2.4.1。网络层变更不增加工具权限，不因失败自动换线或重放命令。旧连接切换后重新查询设备和会话状态。

> 2026-12-20 现行补充，详见[项目快照契约](../vibe-v3.md)。受管 Happy 通过 presence 获取账号设备分区。目录仅首次和手动同步。requireOwnerAuto 未满足必须拒绝。错误关联业务 requestId。Windows 在启动 stdio 读取前验证输入和输出管道同属一个非零进程并固定 PID。每次 IPC 仍核验助手路径、受管父进程、当前会话与凭据证明。禁止在已有阻塞读的管道上再次查询归属。Claude 的 ui_invalidate 仅接受 type、subtype、uuid、session_id、written_at、event 组成的通知外壳并整体丢弃。必须等待有效 init，tools、mcp_servers 均为明确空数组。plugins 按下文固定组合或原零插件路径核验。


> 现行账号、设备与授权规则统一见[总规范正文](../../技术规范.md#账号设备与权限统一规则)。下文仅补充实现和版本演进。与现行规则不一致的旧版说明不得作为新请求的授权依据。


## 2.4.0 现行规则（2026-12-20）

Happy 以 deviceId、grantId、revision 校验每次请求。重新配对后重新读取目录。项目内所有会话动态查询，Codex 支持改名、隐藏、归档、恢复及解除共享。Claude 模型枚举与推理仍需显式审核，工具全选不触发查询。MCP 自动化许可独立。

与历史条款冲突时以总规范的统一规则为准。[迁移与验证](../verification/vibe/access-240.md)


## 2026-12-20 · 2.3.0 适配器

Windows 与 Mac 使用同一 Claude 适配器脚本及审批逻辑。Windows 仅使用 C 盘 Program Files 下 nodejs 的 node.exe 和用户目录 .local/bin/claude.exe。Mac 沿用原路径。安装方须在客户端配置旁的 vibe-claude 目录显式配置 SDK 和与本版完全一致的 claude.mjs。旧脚本不匹配时拒绝加载。未配置不代表已就绪。仅验证离线替身，未调用真实 Claude。

## 2026-12-20 · 远端 Codex 项目与会话管理

Happy 保留 V1 九项工具，新增 [snv_vibe_manage](../vibe-crud.md)。按实时 capabilities 和资源授权执行。仅限 Codex，禁止转发任意 RPC、接收端提交目录及未经授权的历史。原生能力依据提供端实际二进制的协议及受限只读索引，不能核实影响范围时不放行。

[返回技术规范](../../技术规范.md) · 唤醒词 MCP、Skill、snv_、AI 助手、控制权、端口映射、本地vibe、Antigravity、本地模型。

## 历史记录 · 2026-12-19 本机Vibe 与独立授权

仅 snv-mcp --stdio --profile happy 提供 [9 项 Vibe 操作](../vibe-contract.md)。不沿用 13 项自动化权限，其他配置也不能调用 Vibe。仅显式授权资源可经此接口查询，原始 localVibe 和 vibeHistory 响应仍仅限本机。Codex 通过 App Server 读取账号与模型，执行仅限只读文本任务，工具审批请求拒绝。

Claude 本机扫描只做本地文件与包发现，禁止自动启动 CLI 或 SDK。模型查询需在本机单次确认，除指定同账号设备对的普通文本外任务逐次批准，允许续聊时才持久化并可指定原生会话，不支持全文历史。Antigravity 的独立探测使用 ACP initialize 和 agy models，仅供列举，拒绝任务。仅 Codex 的独立模型 codex:image_generation 可在提供方明确支持后进入内建生图链路。纯文本会话保持关闭生图。内联 PNG 通过 artifacts 取回，视频、本地模型、独立平台和旧实验端点禁用。多工具时以 tools[].actions 为准，设备动作并集仅用于概览。

Claude 适配器请求禁用外部插件、工具、MCP、用户和项目设置与业务重试，并检查 init 的三份清单。三个数组均须显式提供。除本文核验的官方组合外，插件非空返回 CLAUDE_PLUGINS_ACTIVE。清单缺失、会话不匹配或初始化前出现正文均拒绝。失败事件 retryable=false，提供端显示错误，禁止自动重试或向接收端透出插件信息。该保护发生在 SDK 初始化通知阶段，不能据此推断模型未执行。

## 本地vibe

### 原生接口与历史发现

原生历史入口检查已知路径的 app-server --help、acp --help。模型清单另行走上述接口。macOS 同时支持 ChatGPT.app 内嵌的 CodexCLI.app。参数帮助匹配只确认子命令可用，不承诺握手、授权或推理成功。桌面端存在不能替代 CLI。Claude Agent SDK 只检查常见全局 npm 和 Python 包目录，找到标记为已发现包、未验证，未找到仍为未知。不得为检查接口发起推理、恢复会话、修改记录或注册远端适配器。

历史独立于程序安装和接口状态。Codex 查 state_5.sqlite 中未归档、agent_role 为空的 threads，优先 name 和 updated_at_ms。Antigravity 查 conversation_summaries.db，按 workspace_uris 分组，空值归入未关联项目。Claude Code 在 projects 一级目录的原生 JSONL 中取 cwd，文件修改时间作为排序依据。缺少目录索引时每个文件仅读头部最多 64 KiB，当前页会话额外读取尾部最多 32 KiB 查找原生标题。目录信息不完整时提示跳过，不从转义文件夹名推测路径。无标题时使用未命名和标识前缀，不以消息正文补全。

参考 Happy Desktop 的 [providerClis 协议](https://github.com/slopus/happy-desktop/blob/ff22e615bbf86dddd30c400978c8b3c5b1a71133/packages/happy-desktop-client/src/protocol/providerClis.ts) 和 Happy Agent 的 [程序发现](https://github.com/slopus/happy-agent/blob/04e254367de6e2bba3610ff6be19aeec66e08300/packages/happy-agent-modules/sources/providerClis/impl/discoverProviderCli.ts)、[登录检查](https://github.com/slopus/happy-agent/blob/04e254367de6e2bba3610ff6be19aeec66e08300/packages/happy-agent-modules/sources/providerClis/impl/checkProviderCliSignIn.ts)。本项目在 Tauri 内实现，只提供扫描，无需启动 Happy Agent。

按独立安装、应用内置、包管理器、PATH 查找 Codex、Claude Code、Antigravity、Grok，额外识别 Cursor。桌面应用与 CLI 独立记录。仅对 Codex、Antigravity 和 Grok 已知位置的可执行程序直接查询版本与登录状态，不执行任意 PATH 命中项或 Windows 脚本。固定参数，不调用 shell，每次最多 10 秒，标准输出与错误各限 64 KiB。供应商 CLI 可能自行联网，扫描结果不提交控制端。扫描不安装程序或 Skill、不发起登录、不开放 MCP 工具、不改变设备授权。

检查 Ollama 清单和 LM Studio 的 GGUF 文件，每个目录树至多检查 2048 项，进入最多三层子目录。文件不代表服务正在运行或能够推理。非标准目录、受限文件或仅保存在系统钥匙串内的套餐可能无法识别。

2.1 使用 snv-mcp --stdio --profile codex。客户端 AI 授权页生成配置，密钥仅交给本地受信任客户端。重置后更新宿主配置。--fake 仅用于协议测试。工具定义见 apps/snv-mcp/tools.json。

Windows 使用本机命名管道，macOS 使用私有目录套接字。每次请求验证随机挑战和 HMAC。模型不得获取登录凭据、设备口令、绑定密钥或自行授权。授权按账号、本机、配置、目标和能力隔离。主开关默认开启，保留手动关闭。终端等同远端用户的命令权限，不能将 exec 限制解释为终端沙箱。

直连为默认，显式允许中继后才可选中继。使用已有会员与已保存的业务口令。服务发布限制对端、协议与服务端口。映射额外限制方向与入口端口。持久规则单独授权，恢复前校验授权版本，连续失败三次暂停。反向监听未知时不得报告可达。

桌面控制需租约及对应能力，鼠标需要最近 15 秒的截图。独立命令退出码和剪贴板扩展需要升级对端。审核日志不记录画面、按键、命令或文件内容。上线验收区分模拟契约、本机 IPC、双端实测。
### 本机安装

Codex、Claude Code、Cursor 提供用户级 Skill 安装。WorkBuddy 与其他客户端导出目录手动导入。配置与授权独立，不覆盖不同内容。macOS 仅发布 Apple Silicon。前端构建通过，第三方宿主和跨机联测需分别验收。

### 2026-12-18 · 2.1.1 本机 MCP 默认策略

仅本机已绑定客户端可访问。Windows 命名管道拒绝远端，macOS 使用私有 Unix 套接字，不创建 MCP 网络监听。主开关缺省开启，已保存的关闭状态优先。服务端设备列表中的本人设备（mine=1）及共享设备（mine=0）无需另行授权，均默认开放全部 13 项能力、直连与中继、TCP/UDP 端口 1–65535。默认走直连，不自动发布服务或发起连接。仅临时连接、归属未知及本机不继承默认权限。按配置关闭设备会存储禁用记录，明确授权覆盖默认值。会员、封禁、设备口令和服务发布检查继续生效。已验证默认、手动关闭重启保留、归属过滤、共享撤销和权限覆盖，跨机仍需实测。

## 2.2 · MCP与AI自动化

snv_devices 与 snv_capabilities 分别展示本机 permissions、口令范围 credentialScopes 和交集 effectivePermissions。snv_mapping 接受 servicePort、entryPort、protocol 和可选 web。both 返回两条独立规则，旧 serviceId 与 servicePort 互斥。执行时还须验证端口、方向、持久化授权、会员和设备状态。映射监听成功不代表应用可达。禁止 MCP 获取或复制口令。


### 2026-12-20 受管 Happy 启动

受管 Happy 只允许 happy profile 的 snv_vibe_*。启动前校验冻结包，Windows 客户端核对命名管道客户端进程路径，配套 MCP 由标准输入输出管道核对 Happy PID。进程内随机凭据配合原有挑战应答，绑定存活子进程与当前账号。禁用、退出或切换账号失效。拒绝未受管调用，不轮换旧绑定。


### 2026-12-20 Mac 空白项目联测

Claude 适配器须与提供端内置脚本字节一致，模型通过用户批准的单次 supportedModels 枚举获取。临时联测使用本机私有的 approved-workspace.json 保存该次返回的 Haiku 条目。仅在已认证同账号连接上按提供端与接收端匹配，合并在公共缓存读取之后，不自动重新枚举。无插件、工具、MCP 和附加系统提示，SDK 内部系统信息不可逐字预审。每轮仍需提供端单次审批。


### 2026-12-21 本机目录与协作

受管本机文本经 IPC 直接调用 Host，使用本机目录路由，不调用对端或建立设备连接。仅开放接口契约列出的五项任务操作。

Windows 受管 Happy 的三个目录工具支持 local=true，详见 docs/vibe-contract.md。本机 IPC 在分派远端之前识别本机请求。不调用 CLI、模型、设备连接或映射。无模型时按已有索引列出项目。禁止返回正文、密钥和原生会话 ID。


### 2026-12-20 同账号项目与受管包

同账号原生项目按设备授权列出。已批准的模型清单在提供端按设备对读取，禁止导入口令候选缓存。临时条目以项目编号限制，提供端核验模型和项目，模型为空时保留目录。Mac 本机的单次查询按钮只发起一次新的模型发现，不代表远端项目已经获准调用。保留提供端每次审批。


### 2026-12-20 任务恢复与审批

Codex 文本准备阶段关闭 shell_snapshot，按 [Vibe 契约](../vibe-contract.md) 报送 progress 和 errorCode。不得用界面解除暂停替代提供端判定，不得自动重发。审批拒绝和超时分别回报，原始异常仅允许脱敏为白名单码。


### 2026-12-20 Vibe V2

受管 Happy 保留 V1 十项，增加 [V2 九项](../vibe-v2.md)。通过 tools/list 与提供端 capabilities 同时确认能力，禁止用桌面显示版本替代能力协商。修正须核对原生 turnId，批准前不得提交，Claude 不参加本次自动验证。


### 2026-12-20 预授权和耗时

限同账号已校验的提供端私有两轮预授权。只认与两条原文完全相同的 UTF-8 摘要。接收端不得附加材料、模型枚举或自动重试。其他情况仍须审批。受管管道隔离目录读、浏览、控制和任务状态，写入超时只查账。

### 2026-12-20 同账号文本审批更新

前述两句临时策略不再限制已启用免审的设备对。仅限提供端已配置的同账号有向设备对，Claude 已授权普通文本新建、续聊和协作消息免逐轮审批。每次请求复核 ownerLinks、提供端私有策略绑定的设备对与授权 ID、项目、模型及动作。口令、其他设备、模型枚举和高风险操作沿用原审批，隔离与撤权不变。

### 2026-12-20 文稿和初始化

system/ui_invalidate、status、session_state_changed 只在无内容且不含工具、插件或 MCP 字段时可在 init 前丢弃。不得当作 init，不降低三项清单校验、会话一致性和工具拦截要求。隔离失败只说明回传被阻断，SDK 可能已发出请求，禁止重投。

### 2026-12-20 Claude 官方组件兼容

仅 macOS 文本 create 及同会话 resume，真实路径 ~/.local/share/claude/versions/2.1.346，校验文件归属、写权限、Apple 信任链、Anthropic 团队 Q6L2SF6YDW、标识 com.anthropic.claude-code 和 CLI、SDK 入口双 SHA-256（见 claude.mjs）。发现指定受管配置路径、指纹不符或验签失败，拒绝该路径。其他运行时只接受空插件清单。版本变化必须重验，不能按项目名、插件名或接收端参数放行。

使用原订阅，初始化回执先核验第一方、订阅标记、无外部密钥来源和空代理、命令。实际 init 还须核验版本、来源、dontAsk、空技能、代理、附加目录、斜杠命令，且 plugins 恰含 cc-plugin-sec-default 和 cc-plugin-privacy 各一次。每项仅 name、path=builtin、source=名称@builtin。缺失、多余、重复及伪造字段均拒绝。仅在当前进程禁用 agents-md、plugin-authoring、verbs 三个附加组件，保留安全及隐私组件。禁用附件、内建代理、技能、项目指令与斜杠命令。保持 safe-mode、空设置来源、空工具、严格空 MCP、工具请求拒绝。不开 bare，不改用户配置。不开全局钩子总开关，订阅钩子事件并阻断异常回传。检测到钩子、插件错误、工具事件、MCP 或会话不符，丢弃缓冲区。初始化回执不能独立证明隔离，事件拦截也不能证明供应商尚未执行。收到成功 result 后才释放文本，禁止自动重投。

2026-12-21　Claude 手动查询必须经本机确认，仅调用一次 supportedModels。macOS 仅已有 owner-models.json 且提供设备、同账号接收设备、ownerLinks、入站权限与会话复核通过时，原子替换该设备对清单。拒绝重复或无依据条目。禁止按名称猜测可用性，不自动探测。Happy 仅在首次连接或手动刷新更新。临时工作区 Haiku 限制不得套用到同账号原生项目。

2026-12-21　macOS 受管 Happy 使用 Unix 套接字对端 UID、PID 与 proc_pidpath 核验同目录 snv-mcp，另核验存活 Happy 父进程与一次启动凭据。不得将 macOS 的准入退化成仅检查进程名称。Windows 管道校验保持不变。

2026-12-21　create、dispatch 接受可选 reasoningEffort，模型支持列表为 supportedReasoningEfforts。显式值需新版对端并按模型核验。运行中提及若带强度则排队。Claude 仅将值传入 SDK effort，不拼接到提示词。

### 2026-12-22 Codex 项目技能

项目页 projects.items[].skills 可选，示例 [{"name":"demo"}]，每项仅返回名称，按名称排序最多 256 项。缺失或空数组时不展示候选。create 和 dispatch 可传 skillName，格式为 ^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$，不含 / 前缀，仍需非空 prompt。技能名参与幂等校验，运行中技能提及排队，不走纯文本 steer。非法参数 INVALID_ARGUMENT，口令调用 PERMISSION_DENIED，不支持的执行器 UNSUPPORTED。已受理后技能复核失败以 SKILL_UNAVAILABLE 终止，不降级为普通文本，不自动重发。

### 2026-12-22 原生 Agent（同主题旧条款由此替代）

首次目录或用户手动刷新时，projects.items[].agentCapabilities 返回 autoSelect、skills、plugins、tools、mcpServers。仅展示安全名称及可选 pluginId、enabled，不传目录中的技能文件路径、指令正文、工具参数、原始结果或凭据。原 items[].skills 为兼容字段。优先使用 agentCapabilities，缺少能力信号时不能推断 Agent 可用。按 nextCursor 分页，响应过大时每页可少于五个项目，单项目截断标记 partial。普通发送不增加跨机预检。

create 和 dispatch 可选 executionMode=agent 或 text。显式 skillName 与 toolName 互斥，要求非空 prompt。名称为一段或以冒号连接的两段，每段匹配 [A-Za-z0-9][A-Za-z0-9._-]{0,99}。选择名称隐含 agent，与显式 text 冲突。旧提供端不认识 create_agent / dispatch_agent 时拒绝，不回退为普通文本。缺省无选择的旧调用仍走受限模式。requireOwnerAuto 仍校验提供端同账号策略，口令调用不传此条件。技能、工具和执行模式参与幂等，忙碌时排队，不套用纯文本修正。

progress 复用原任务事件序号，stage 包括 skill.selected、tool.started、tool.completed、tool.failed，附 name 和 toolCallId。skill.selected 仅表示指定技能。显式工具依赖模型产生参数，仅对应原生工具成功结果可确认，未调用返回 TOOL_NOT_CALLED。不可用返回 SKILL_UNAVAILABLE、TOOL_UNAVAILABLE。重连按序补读，不重发执行。

Codex 使用目标 cwd 的 App Server，复核 skills/list、mcpServerStatus/list 和登录状态，显式技能采用原生 skill 输入。原生模式与受限文本分开复用进程。Claude 使用官方 SDK 的 supportedCommands、mcpServerStatus 和系统内原有配置，显式技能使用 /名称，工具只接受已连接服务。枚举和显式工具复核时短暂等待 pending，禁用和未授权项不代为放行。纯文本保留 CLAUDE_PLUGINS_ACTIVE 等检查。原生审批无法交互时拒绝，禁止自动同意。插件列表由可用技能命名空间推导，不是市场安装清单。

2026-12-22 · 2.4.1 受管目录并发与 Claude 条件受理。原本机 projects 排队 21655 ms、处理 15495 ms，超过 25 秒。受管助手为本机目录独立分配管道，远端目录借用空闲管道，保留逐次身份和消息校验，禁止重投。Mac 将 create_agent 和 create_skill 纳入同账号策略匹配，仍核对提供端、接收端及授权，保留 requireOwnerAuto。旧口令不获得同账号身份。助手 2 项测试通过，正式三机并发耗时和 Mac 切换后回归待复核。

2026-12-22 · 2.4.1 本机 Codex 目录优化。受管本机 projects 同一快照使用独立临时目录中的只读发现进程。原生 config/read 含层信息的摘要一致时复用工具清单，skills/list 批量发送工作目录并逐项精确匹配，目录有差异或无法验证的项目仍走逐项目探测。缓存键包含刷新代号、可执行文件及项目路径，最多缓存 256 项。新刷新切换代号，旧页不得写回。执行时单独按原生项目复核，不复用扫描进程。无远端协议变更。30 个核心测试通过，2 个按需测试默认跳过。额外手动运行六个临时项目的无推理探针，两次均通过隔离及刷新删除验证。正式全目录计时待切换。

2026-12-22 · 受管助手在本地 schema 校验拒绝 create / dispatch 时，返回 INVALID_ARGUMENT、原业务 requestId 和 acceptance=rejected。只有明确未进入 IPC 的本次校验失败可用此标志，通信未知不改判、不自动重试。原生入口仅提交显式业务字段，禁止透传界面 choices 等状态。新旧助手 --fake 离线对照均接受 executionMode=agent 与 skillName=pdf:pdf 组合，附加 choices 旧版误标 unknown，新版为 rejected。助手单测 2 项通过。

### 2026-12-22 双端同账号策略

提供端 vibe-claude 目录下的 owner-models.json 和 owner-text.json 只接受本机预置记录。Windows 以当前用户 DPAPI 分用途保护二进制记录，拒绝明文、重解析点及用途混用。macOS 仍要求当前用户所有的私有普通文件。更新模型前复核已有绑定与清单，写入前复读原记录并以同目录文件替换。缺少记录时不创建。仅供 macOS 的历史临时目录登记不参与正式设备授权。系统许可与原生工具安装状态按所在设备独立判断。
