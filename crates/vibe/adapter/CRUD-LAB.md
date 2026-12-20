# Codex 共享管理隔离测试端

这是提供端、测试控制服务和 Happy MCP 的本地联调包。它只运行在当前机器的私有测试环境，无需登录正式客户端。不包含桌面安装程序或正式设备身份。Windows 版未签名，macOS 版须在目标机编译。

## Windows x64

需要 Python 3.10 以上及已安装的 Codex App Server。在解压目录打开 PowerShell，运行以下命令。

```powershell
./start-crud.ps1 -Smoke
./start-crud.ps1
```

第一条启动自动验证并退出。第二条只启动一个新的临时测试服务，打印 happy.json 的路径，供 Happy 私有绑定使用。支持通过 -Codex 指定可信 codex.exe 的完整路径。关闭测试时在该窗口按 Ctrl+C。

## macOS 源码包

需要 Rust 1.95、Xcode 命令行工具、Python 3.10 以上和本机 Codex。首次构建可能下载 Cargo.lock 中的依赖。在解压目录运行以下命令。

```sh
sh crates/vibe/adapter/build-crud-macos.sh
cd target/crud-kit
python3 -I crud-smoke.py --control ./snv-crud-lab --mcp ./snv-mcp --codex "$(command -v codex)" --serve
```

若通过桌面应用安装 Codex，可将最后的可执行路径换成本机可信的 Codex 二进制。去掉 --serve 后仅执行自动验证。编译结果仅供本机实验，未做公证。

## 边界

每次运行创建独立临时目录、CODEX_HOME、临时身份、一条空白线程、一个额外待注册目录和本机回环 QUIC 会话。只允许 Happy 配置访问临时授权。生成的 happy.json 包含绑定凭据，不要转发、上传或提交。服务最长运行两小时。测试目录保留供核查。清理时只处理本次测试专用目录。

管理测试关闭推理和原生删除。推荐先改名、注册并解除额外目录共享，再对空白线程执行归档与恢复。恢复不会重新共享，隐藏也不会自动撤销。要重新获得独立样本请重新运行脚本。桌面归类只显示操作指引。该测试不证明公网互连、付费链路或生产授权已启用。
