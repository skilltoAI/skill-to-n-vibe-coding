# 2026-12-20 远端 Codex 项目与会话管理

## Windows Happy 与 Mac 提供端实机验证

此前仅完成本机验证，现已补测。安装并打开 Mac 2.2.0 独立 CRUD 测试版，在独立 CODEX_HOME 用 App Server 创建两条空白测试线程。测试专用临时身份和预选目录由夹具初始化。用户确认钥匙串授权后重新配对。Windows 隔离接收端仅为测试控制地址加入本次 HTTPS 证书，业务为原生 QUIC direct，Happy 通过 Electron 页面及配套 MCP 执行。

Happy 列出一个项目和两条会话。页面验证隐藏、原生标题更改、归档、归档列表、恢复，以及注册预选目录、更改显示名、解除共享。Mac 管理日志中七个操作各一次。原生库只读复查两个线程均未归档，用户消息计数均为零，标题变化已落盘。解除共享后目录保留。未做永久删除、推理或桌面自动归类。空白会话在提供端创建，未通过 Happy 发起新推理。

## 2.3.0 发布配置

两端共用前端入口文件，主 JS 与 CSS 的 SHA-256 分别为 4e099f2208bd459fef49014e74cfe4a022ea047b56b5c85e91db79f638c23115 和 705926ec08df10b4908da4dd6c369935229adc31f5c7916b1aa5fe8dc2a998e5。前端通过 194 项、Vibe 与控制端通过 32 项（忽略 3 项）、MCP 通过 1 项。Mac DMG 通过挂载及签名校验，内置 Happy MCP 列出十项工具。以上不代表两端所有平台特性均已实机验收。

## macOS arm64 桌面镜像补充交付

在先前源码包交付后，授权中继恢复。以 b2354b6 及工作区增量构建独立桌面测试版。构建机为 macOS 27.0 arm64，Rust 1.95，部署目标 macOS 13。使用单独临时目录和锁定依赖离线编译，嵌入通过前端测试的 dist。Release 使用 opt-level 2、关闭 LTO，主程序启用 tauri/custom-protocol。编译过程保留过程宏所需符号，最终仅对成品执行 strip -x。签名前将权利文件规范化为 XML，未添加新权限。

镜像文件 `skillto-n-vibe-2.2.0-crud-test-macos-arm64.dmg` 共 9,829,776 字节。Mac 下载目录与 Windows output 的 SHA-256 均为 `0a64aa2de19d6244bf85f1a75aada1f2d71a45f20f99a6785ab337c7e5181b6a`。仅在指定两机之间回传镜像，临时传输入口已关闭。

应用 Skillto Vibe CRUD Test.app 和 snv-mcp 均为 arm64，依赖检查仅见系统库。DMG、应用和内嵌 MCP 使用 ad hoc 签名。镜像校验通过，只读挂载后 codesign --verify --deep --strict 通过。镜像内 MCP 的 happy 配置经 initialize 及 tools/list 返回十项工具，含 snv_vibe_manage。已正常卸载镜像。没有安装或启动新桌面应用，未使用原有授权、会话或模型做业务测试。签名未经 Apple 公证，未验收 Gatekeeper 首次打开、登录及新版跨机写操作。

[接口契约](../../vibe-crud.md) · [隔离测试说明](../../../crates/vibe/adapter/CRUD-LAB.md) · [测试脚本](../../../crates/vibe/adapter/crud-smoke.py)

## Windows 隔离联调

本轮使用新建临时目录、独立 CODEX_HOME、临时授权和本机回环 QUIC，走 Happy 专用 stdio MCP 与 Rust 提供端。用真实 Codex App Server 的 thread/start 创建无轮次会话，未发送推理请求。测试工具列表包含原九项和管理工具。原有授权默认无管理权限，普通 MCP 配置不开放管理工具。

- 在提供端预选的额外目录上依次验证注册、修改共享名称、拒绝旧版本、解除共享。桌面项目归类返回 manual_required。
- 在新建空白会话上通过 thread/name/set、thread/archive、thread/unarchive 验证原生改名、归档列表和恢复。恢复后正常列表和本授权归档列表均不含该会话。只读复核测试库中的名称、归档标记及 has_user_event=0。未直接写入 Codex 内部库或会话文件。
- Happy 侧独立报告 Electron 页面在隔离环境完成上述六项变更及第七项隐藏，刷新后不再出现。旧 Mac 测试版仅读取授权目录和探测管理能力，返回 UNSUPPORTED，保留 V1。
- 原生操作依赖授权范围内的精确线程、目录、归档状态及子会话关系校验，无法确认影响范围时拒绝。没有执行永久删除、读原会话正文、调用 Claude 或变更旧授权。共享资源版本只覆盖提供端管理变更，不能替代其他 Codex 进程的并发控制。

## 自动化与交付物

前端通过 193 项并成功构建，桌面 Rust 定向通过 11 项（过滤 217 项），Vibe 与控制端通过 32 项（忽略 3 项），MCP 通过 1 项。独立启动 happy_lab 再验证传输。Windows x64 未签名测试包解压后通过 start-crud.ps1 -Smoke。包内没有绑定密钥，不带 -Smoke 启动时按本机私有路径生成 happy.json，最长两小时。未覆盖原安装。

macOS 源码包在 Windows 解压核对依赖和构建目标，包含原生构建脚本。授权终端直连失败，中继返回 MEDIA_UNAVAILABLE，未在 Mac 编译、签名或运行新版。两个包用于独立测试，未发布桌面安装程序。Mac 跨机管理写入、公网传输、生产部署和桌面自动归类均未验收。

# 2026-12-19 Vibe 验证记录

本轮代码基于 `codex/skillto-n-vibe` 的 `b2354b6` 和本地增量。Windows x64 保持客户端版本 2.2.0。另在 Mac 独立安装测试应用。未提交、推送、切换生产或修改原设备授权。

## 原生双机实验

macOS 27 arm64 使用 Rust 1.95 和锁定依赖编译桌面端、MCP 与控制服务，测试 .app 使用独立标识和 IPC。测试副本关闭更新、传统远控、开机启动和本机历史扫描，禁用 Claude。仅在私有临时库初始化一个 Codex 文字项目和一条面向指定接收机的 Vibe 口令，保留原生配对流程。未授予完整历史、文件、终端、桌面、映射或中继。签名校验通过，启动后可观察到 macOS、pair_version=2 和持续心跳。Windows 经受限测试网络访问 /health 返回 ok。

两台原生测试客户端完成设备口令挑战、建立 direct 会话、生成 Windows Happy 绑定。最初 Mac 访问自身虚拟网卡以及 Windows 直接访问测试协调端时出现 QUIC 超时。专用协调入口改用 Mac 回环监听与只允许指定 Windows 来源的 UDP 入口，保留证书校验、票据校验与端口，仅归一化这两个已知候选地址。协调服务收到双方有效票据，直连业务走原生客户端 QUIC。该拓扑验证的是测试网络内的应用层直连，没有验证公网打洞。未使用前一轮终端业务桥。

Happy 打包页面显示一个 Codex 模型、一个项目，初次任务后会话从零变为一。Mac 侧核对两条 completed 任务、同一原生会话、一个临时目录、五个文本事件，结果为 SNV_OK 和 Puddle。工作目录无新增文件。接收端独立复核项目路径隐藏、完整历史返回 PERMISSION_DENIED、旧授权版本返回 AUTH_CHANGED。Windows 测试端重启后重新建立 direct 会话，仍可读取相同授权目录。

Mac 提供端原始截图（本机留存） · Windows Happy 双轮截图（本机留存）。Mac 的“我的设备”列出该机可接收的资源，本次仅提供，因此列表为空。截图中握手超时提示来自较早失败的连接，重连后仍保留。以当前控制端票据及实际任务事件核对连通性。

Windows 重启测试客户端并重新打开 Happy，从授权会话树选择刚创建的会话后，第三轮再次返回 Puddle（本机留存）。Mac 提供端任务库显示三条 completed、一个原生会话、一个临时项目、七个文本事件，没有新增项目文件。

撤权由 Mac 测试程序的独立凭据库触发。仅删除该测试凭据并加入 withdrawn 队列，客户端正常轮询提交 revokeCredential。审计记录显示原生连接因 access removed 结束，控制端配对、提供端凭据及待处理撤权均归零。通过 Happy 绑定重读目录返回零台设备，Happy 页面清空会话、禁用发送（本机留存）。本次没有测试提供端手动点击删除按钮或带运行中任务的真机撤权。保留 Mac 测试程序和限时控制服务，不重新授权。

撤权后接收端再次使用原 grant 请求 projects 得到 AUTH_CHANGED。旧的三个独立实验进程已按路径和启动参数确认后停止，部署用的短时文件传输和 UDP 诊断端口已关闭。Mac 原客户端与用户 Applications 下的独立测试应用并存。测试控制服务及专用 UDP 入口按临时身份到期时间自动退出，设定为北京时间 2026-12-20 02:45:32。Windows 回环转发器另有两小时退出计时。这里只核对了退出条件，未等待到期。Mac 测试应用保留安装，退出控制服务不会恢复已撤销的授权。

### 23:17 用户自测窗口

撤权验证结束后，根据新授权生成全新编号和配对口令，只向原 Windows 测试身份开放 Codex-Lab 的 gpt-6-luna 文字模型，以及标题、新建和续聊。显式选入上一轮三条已完成任务所共有的唯一原生会话，未继承原授权的其他资源。Windows 重新配对，Happy 只读查询确认 direct 在线、一个模型、一个项目、原会话可见，实际路径隐藏。恢复操作未发送推理请求。原授权保持失效。

本次授权与测试身份共用原到期时间，北京时间 2026-12-20 02:45:32。Windows 临时回环入口原有两小时计时，另安排一次限时接续。只在原进程到时正常退出、测试客户端仍运行且端口空闲时接续，不注册系统服务或开机项。未等待计时交接和最终退出。

## Windows 本地包

`output/vibe-20261219-windows-x64` 中两个可执行文件均未签名。已复核 NSIS 校验、LZMA 解压、x64 PE、安装包内主程序的打包标记及配套 MCP 二进制。未执行覆盖安装。

```text
6115127b3464ae8291302935e667e1dd2ccdc148abbfb0ab40ccc40de2ebf70d  skillto-n-vibe_2.2.0_x64-setup.exe
89cf73ddcfd04cd3b933a86e8eee3dc82c03fa875570cf6e9ab05e6435b64d1b  skillto-n-vibe-control.exe
```

## 真机结果

| 路径 | 观察 | 验收边界 |
| --- | --- | --- |
| Windows Codex | 原生 App Server 的 account/read 为 ChatGPT，model/list 列出 9 个模型。固定任务返回 SNV_OK，重复 requestId 对应同一 taskId | 使用临时工作区和隔离控制库 |
| Mac Codex | ChatGPT.app 内置的 CodexCLI.app 识别成功。Happy 的 liveBridge 经私有绑定得到 9 个模型。gpt-6-luna 在同一原生会话两轮分别返回 SNV_OK 和 Puddle | 首个以 code 为题的验证中第二轮拒绝透露可能的秘密。改为虚构宠物后通过。未访问已有项目 |
| Codex 图片 | 本机原生接口 modelProvider/capabilities/read 返回 imageGeneration=true。临时只读线程的模型、提供方、目录、审批以及网络策略检查通过 | Mac 上一次性人工确认超时，没有发送真实生成请求，没有取得真实图片 |
| Claude | 本轮明确授权的 supportedModels 1 次、业务推理 2 次。新建空项目，仅一个 Haiku 原生会话，原生回复分别为 SNV_OK 和 Puddle。两轮 Happy 临时适配均返回 failed | 首轮未回传标识，只读确认唯一会话、指定原文和成功结果后，用该会话原生 ID 续第二轮。第二轮初始化信息证实插件条目 5、工具 0、MCP 0。不能认定零插件，也不能记为 Happy 端到端成功。没有第三次尝试 |
| Antigravity | 原生索引发现与模拟 ACP initialize、模型过滤通过 | 未实测可用的 agy acp，不创建或恢复 ACP 会话，不声称推理可用 |

Mac 文本联调分两段。Windows 隔离控制库、模拟身份、本机回环 QUIC、命名管道和实际 MCP 客户端负责目录与任务。获准的临时桥经原有终端通道访问 Mac 测试目录。直连未通，使用现有获准的中继。传输链路不等同于两台正式客户端互连。临时 Happy 配置仅保存在当前用户私有目录，服务有两小时上限，配置不随交付物分发。不要复用失效配置。

## Claude 计数与隔离

本轮业务层只提交以下两条用户文本，每条一次，无业务层重试，第二轮沿用首轮的原生会话。

1. `Remember the fictional pet named Puddle. Reply only SNV_OK`
2. `Reply only with the name of the fictional pet.`

SDK 选项设置空插件、空工具、空设置来源和严格空 MCP，未附加自定义指令或文件，显式关闭可控的重试。单次入口使用独占标记防止重复执行。原生记录只有两条用户消息和两条助手文本，未观察到工具调用。SDK 自行添加的系统、环境及账号信息不属于业务提示词，未记录其内容。底层传输次数无法从会话记录推断。首轮原始失败原因没有独立错误码，第二轮明确检测到非空插件列表。一次性入口已退出，授权次数已用完。

更早一轮为独立的临时验证。两个不同作业均出现启动、文本及完成事件，固定文本都是 `Reply only SNV_OK`，返回 SNV_OK。临时桥脚本与部署副本一致，未携带历史会话，未持久化会话。两次任务的发起方归属及底层重试次数不能仅凭文件判定。这两次不包含在本轮限次内。

正式适配器仅在 init.plugins、init.tools 和 init.mcp_servers 都是空数组时放行。正式代码改动后仅使用本地替身，没有再启动真实 Claude。遇到 `CLAUDE_PLUGINS_ACTIVE` 等错误拒绝输出并提示用户，不能承诺 SDK 通知到达时模型尚未执行。

## 回归测试

| 检查 | 结果 |
| --- | --- |
| 桌面前端类型检查、单测和 Vite 构建 | 193 通过 |
| Windows 原生 company 模块 | 10 通过，其他 217 项没有执行 |
| network、控制服务和 snv-vibe | 33 通过，4 个显式忽略。忽略项为平台钱包、Studio、私有联调服务和需二进制的绑定测试 |
| 实际 snv-mcp.exe | 单独运行 happy_binding_binary 通过。正确绑定读到授权，错误绑定被拒，9 个工具且不暴露终端。MCP 清单测试另有 1 项通过 |
| 管理后台与网关 | 管理后台构建、内嵌静态文件的控制服务 release 构建成功。网关登录和撤权测试 1 项通过。另以随机回环端口和一次性数据库运行交付版控制端两次，核对健康检查、管理静态文件、v8 重开、测试登录、4 种权限掩码和无效请求拒绝 |
| 桌面界面 | 本地模拟 Tauri 返回，检查首屏上限、更多、项目搜索、失败重扫、窄屏深色、两工具授权、隔离提示与关闭。没有访问实际设备账号 |

- 测试库从 v7 升 v8，重复打开后保留原策略。管理员上限、设备级启停、口令和同账号不同设备的隔离均有断言。A 给 B 的授权不能用于 C，也不能打开桌面、终端或映射。另有十设备仿真，包含直连和中继、随机端口、并发读取。
- 续建使用生产函数判断时间阈值，模拟时钟覆盖到期前 300 秒、离线和重试窗口。真实回环 QUIC 直连与中继各完成一次新旧连接交接、旧连接关闭后新连接继续服务、关闭接收权限后断连并拒绝再签票。不是连续 24 小时浸泡测试。
- 任务覆盖同名不同目录、每机跨工具最近 5 项、项目下 5 条会话、分页搜索、历史拒绝、创建者隔离、会话互斥、幂等冲突、审批拒绝与重复批准、待批时取消或撤权、重启状态 unknown。
- 离线模拟使用项目内固定 JSON 事件和临时 Node 测试程序。正式 Claude 适配器的测试副本只替换 SDK 模块导入，隔离用户目录。空插件两轮成功，5 个模拟插件、工具、MCP、缺失清单和提前结果全部拒绝，错误事件不含消息正文或插件名称。
- Codex 图片只允许明确选择的 `codex:image_generation`，不继承文本权限。单次批准后需有效的原生完成事件和可解码内联 PNG。测试覆盖超过两个分块的数据重组、拒绝、撤权、越界、仅 fileId、生成失败以及其他工具事件。旧独立媒体授权、视频和本地模型不可执行。测试未调用外部媒体服务。

## 复核入口

在根目录运行 `cargo test --locked -p network -p skillto-n-vibe-control -p snv-vibe`。Windows 如有本地新构建的 sidecar，设置 SNV_MCP_TEST_EXE 为其绝对路径，单独运行 `cargo test --locked -p skillto-n-vibe-control vibe_tests::happy_binding_binary -- --ignored --exact`。该项使用一次性管道和模拟身份，无需正式客户端。不要批量运行忽略项。

在 apps/snv-mcp 运行 `cargo test --locked`。在 apps/desktop 运行 `npm test` 和 `npm run build`。Windows 使用既有静态运行库配置，在 apps/desktop/src-tauri 运行 `cargo test --locked --release --lib company::`。后台网关测试的工作目录为 apps/admin/dist，将 deploy 加入 PYTHONPATH。

接口参考 [Codex App Server](https://developers.openai.com/codex/app-server/)、[Claude Agent SDK](https://platform.claude.com/docs/en/agent-sdk/typescript)、[Antigravity ACP](https://antigravity.google/docs/cli/acp/) 和 [Antigravity CLI](https://antigravity.google/docs/cheatsheet/)。

## 界面截图

以下截图使用测试数据，设备名称、路径、模型和会话为样例。

设备卡片（本机留存） · 授权明细（本机留存） · 跨设备项目树（本机留存） · 多工具口令（本机留存） · 本机Vibe（本机留存） · 窄屏深色（本机留存） · 隔离错误（本机留存）

## 交付和限制

本轮不包含生产数据库迁移、Linux 部署、macOS 安装包、已有 Windows 安装升级或卸载。尚未验证正式客户端多机全天在线、物理断网恢复、真实生成图片及多平台 UI。拒绝未支持的写入、执行或危险操作。审批仅适用于已实现的任务类型。取消本地任务不能保证撤回已发送的请求。网页预览和第三方媒体服务不开放。
