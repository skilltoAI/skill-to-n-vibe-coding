# skillto-n-vibe 2.0 个人远控

基于 Airhand v0.4.7。登录后自动绑定设备。仅显示本人和账号共享的设备，不接管默认路由或 DNS。

## 构建

- 管理后台使用 Node.js 24。进入 `apps/admin` 执行 `npm ci && npm run build`。构建出的 HTML 和 JS 在编译控制服务时嵌入二进制。缺少前端产物时，服务端只展示构建提示。
- 服务端使用 Rust 1.95，执行 `cargo test --locked -p skillto-n-vibe-control`。设置环境变量 `SNV_LARGE_TEST=1` 可运行 1 GiB 断点续传用例。Linux x64 可执行 `./deploy/build-linux.sh` 生成部署包。
- Windows x64 需安装 Visual Studio C++ 组件、Windows SDK、CMake、Rust MSVC、WebView2 和 Node。进入 `apps/desktop` 执行 `npm ci`、`npm test`、`npm run tauri build -- --bundles nsis --no-sign`。安装程序限当前用户。终端和桌面以登录用户权限运行。
- Mac 需使用 macOS 13+、Xcode 和 CMake。执行 `rustup target add aarch64-apple-darwin x86_64-apple-darwin`，在同一桌面目录执行 `npm ci`，随后分别执行 `npm run tauri build -- --target aarch64-apple-darwin --bundles dmg` 和 `npm run tauri build -- --target x86_64-apple-darwin --bundles dmg`。当前为 ad hoc 签名，正式分发还需 Developer ID 签名及公证。首次被控时需授予屏幕录制和辅助功能权限。
- 桌面端使用系统浏览器。默认 issuer 为 `https://www.skillto.ai`，测试时在编译前设置 `SNV_ISSUER`。生产和联调环境应使用不同的数据库、凭据和设备授权。

## 部署与平台联调

备份现有库，在副本执行 004、005、006 并检查完整性。旧版回退须配套恢复数据库。控制服务仅监听本地 HTTP，通过 Caddyfile.example 白名单提供客户端 API，协调与中继使用 UDP 8838。管理站点另按 [部署说明](../deploy/admin.md) 配置 SSO 并加载 admin/index.html，确保脚本路径为 /admin/admin.js。

SNV_WALLET 指向平台 /api/skillto-v2/network，SNV_WALLET_TOKEN 仅存于受限环境文件。仅使用 checkout 和 order-status。收银台单次付款，服务端查单生效。不要在浏览器或日志中传递服务密钥。

## 使用

登录后在设备卡上点铅笔修改名称，共享设备只改本机备注。通过账号分享码建立长期共享，撤销后不再列出。临时快连输入完整设备 ID 和访问口令。端口映射另需显式发布并授权。被控方免费，发起方在会员中心选择直连或高速中继。新用户试用 72 小时，老用户不补发。两端须更新到 V2。

## 验证边界

自动化回环与真实跨境传输分开验收。实付和退款需单独验证。历史版本验收记录见 [旧版验证](verification.md)。
