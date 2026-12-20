# skillto-n-vibe 2.2 个人远控

基于 Airhand v0.4.7。登录后自动绑定设备。仅显示本人和账号共享的设备，不接管默认路由或 DNS。

## 本机Vibe 与 Happy

在“本机Vibe”检查已安装的工具、原生会话与模型清单。模型输入支持图片不代表能够生图。AI 订阅与客户端线路权益分别显示。

1. 在“共享本机”分别启用提供和接收。管理员上限、设备权限和本机资源许可一起生效。
2. 提供端新建独立 Vibe 口令，指定接收设备 ID，选择工具、模型、项目和需要共享的已有会话。只开放标题时，接收方不能读取完整历史。续聊的回复仍可能涉及过去的上下文。
3. 接收端配对后，在“我的设备”卡片查看在线情况和授权明细。跨设备目录支持分页和搜索。默认直连，中继须明确授权。
4. 在“AI 授权”选择 Happy · Vibe 并生成本机绑定。私有配置仅交给受信任的本机客户端。不要把密钥复制到聊天、仓库或工单。详见 [接口契约](vibe-contract.md) 与 [实测边界](verification/vibe/README.md)。

## 构建

- 管理后台使用 Node.js 24。进入 `apps/admin` 执行 `npm ci && npm run build`。构建出的 HTML 和 JS 在编译控制服务时嵌入二进制。缺少前端产物时，服务端只展示构建提示。
- 服务端使用 Rust 1.95，执行 `cargo test --locked -p skillto-n-vibe-control`。设置环境变量 `SNV_LARGE_TEST=1` 可运行 1 GiB 断点续传用例。Linux x64 可执行 `./deploy/build-linux.sh` 生成部署包。
- 打包桌面端前按 [.github/workflows/desktop.yml](../.github/workflows/desktop.yml) 构建 snv-mcp，放在 apps/desktop/src-tauri/binaries，按当前 Rust target 命名。Windows 使用 snv-mcp-x86_64-pc-windows-msvc.exe。
- Windows x64 需安装 Visual Studio C++ 组件、Windows SDK、CMake、Rust MSVC、WebView2 和 Node。进入 `apps/desktop` 执行 `npm ci`、`npm test`、`npm run tauri build -- --bundles nsis --no-sign`。安装程序限当前用户。终端和桌面以登录用户权限运行。
- Mac 需使用 macOS 13+、Xcode 和 CMake。执行 `rustup target add aarch64-apple-darwin`，在同一桌面目录执行 `npm ci`，随后执行 `npm run tauri build -- --target aarch64-apple-darwin --bundles dmg`。当前为 ad hoc 签名，正式分发还需 Developer ID 签名及公证。首次被控时需授予屏幕录制和辅助功能权限。
- 桌面端使用系统浏览器。默认 issuer 为 `https://www.skillto.ai`，测试时在编译前设置 `SNV_ISSUER`。生产和联调环境应使用不同的数据库、凭据和设备授权。

## 部署与平台联调

备份现有库，在副本执行 所需迁移至 007 并检查完整性。旧版回退须配套恢复数据库。控制服务仅监听本地 HTTP，通过 Caddyfile.example 白名单提供客户端 API，务必同步配对、撤销和映射状态接口，否则新功能会返回 404，协调与中继使用 UDP 8838。管理站点另按 [部署说明](../deploy/admin.md) 配置 SSO 并加载 admin/index.html，确保脚本路径为 /admin/admin.js。

SNV_WALLET 指向平台 /api/skillto-v2/network，SNV_WALLET_TOKEN 仅存于受限环境文件。仅使用 checkout 和 order-status。收银台单次付款，服务端查单生效。不要在浏览器或日志中传递服务密钥。

## 使用

1. 两端均更新至 2.2。在被控端打开「共享本机」，新建具名口令并勾选所需权限。若只需网页映射，建议只勾选映射、TCP 和服务端口 8080。查看或复制邀请需本机身份验证。内置终端还需打开终端开关，不提供标准 SSH 协议。
2. 发起端点击「添加共享设备」，填写对端 ID 和长期口令。设备在账号内可见，其他电脑需各自验证。编辑卡片可添加其他权限口令或忘记已有授权。临时访问走快速连接，勾选一次性口令。
3. 选择卡片线路，使用桌面、终端、文件或映射入口。映射页直接填服务和入口端口，无需提前发布。例：本机运行 Studio 时选「本机 → 远程」，TCP 8080 → 8089，保留默认勾选的网页兼容模式，在对端打开 http://127.0.0.1:8089 。若出现登录页或 401，继续使用应用自身的登录验证。HTTPS、SSH、数据库等请关闭网页兼容。
4. 在 AI 授权页安装对应 Skill，按本地客户端配置绑定。snv_mapping 可用 servicePort、entryPort、protocol 和 web，详见 [工具表](skillto-n-vibe-MCP-36-Tools-zh-CN.md)。MCP 不接收或返回设备口令。

被控方免费，发起方在会员中心选择直连或高速中继。新用户试用 72 小时，老用户不补发。

## 验证边界

自动化回环与真实跨境传输分开验收。实付和退款需单独验证。历史版本验收记录见 [旧版验证](verification.md)。
