# MCP 与 AI 自动化规范

## 2.4.0 现行规则（2026-12-20）

Happy 以 deviceId、grantId、revision 校验每次请求。重新配对后重新读取目录。项目内所有会话动态查询，Codex 支持改名、隐藏、归档、恢复及解除共享。Claude 模型枚举与推理仍需显式审核，工具全选不触发查询。MCP 自动化许可独立。

与下文旧版本冲突处以本节为准。[迁移与验证](../verification/vibe/access-240.md)


## 2026-12-20 · 2.3.0 适配器

Windows 与 Mac 使用同一 Claude 适配器脚本及审批逻辑。Windows 仅使用 C 盘 Program Files 下 nodejs 的 node.exe 和用户目录 .local/bin/claude.exe。Mac 沿用原路径。安装方须在客户端配置旁的 vibe-claude 目录显式配置 SDK 和与本版完全一致的 claude.mjs。旧脚本不匹配时拒绝加载。未配置不代表已就绪。仅验证离线替身，未调用真实 Claude。

## 2026-12-20 · 远端 Codex 项目与会话管理

Happy 保留 V1 九项工具，新增 [snv_vibe_manage](../vibe-crud.md)。按实时 capabilities 和资源授权执行。仅限 Codex，禁止转发任意 RPC、接收端提交目录及未经授权的历史。原生能力依据提供端实际二进制的协议及受限只读索引，不能核实影响范围时不放行。

[返回技术规范](../../技术规范.md) · 唤醒词 MCP、Skill、snv_、AI 助手、控制权、端口映射、本地vibe、Antigravity、本地模型。

## 2026-12-19 · 本机Vibe 与独立授权

仅 snv-mcp --stdio --profile happy 提供 [9 项 Vibe 操作](../vibe-contract.md)。不沿用 13 项自动化权限，其他配置也不能调用 Vibe。仅显式授权资源可经此接口查询，原始 localVibe 和 vibeHistory 响应仍仅限本机。Codex 通过 App Server 读取账号与模型，执行仅限只读文本任务，工具审批请求拒绝。

Claude 本机扫描只做本地文件与包发现，禁止自动启动 CLI 或 SDK。模型查询需在本机单次确认，任务逐次批准，允许续聊时才持久化并可指定原生会话，不支持全文历史。Antigravity 的独立探测使用 ACP initialize 和 agy models，仅供列举，拒绝任务。仅 Codex 的独立模型 codex:image_generation 可在提供方明确支持后进入内建生图链路。纯文本会话保持关闭生图。内联 PNG 通过 artifacts 取回，视频、本地模型、独立平台和旧实验端点禁用。多工具时以 tools[].actions 为准，设备动作并集仅用于概览。

Claude 适配器请求禁用插件、工具、MCP、自定义设置与业务重试，并检查 init 的三份清单。只有三个数组全部显式为空才允许回传。插件非空返回 CLAUDE_PLUGINS_ACTIVE。清单缺失、会话不匹配或初始化前出现正文均拒绝。失败事件 retryable=false，提供端显示错误，禁止自动重试或向接收端透出插件信息。该保护发生在 SDK 初始化通知阶段，不能据此推断模型未执行。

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
