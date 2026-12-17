# Airhand macOS 客户端构建

[third_party/airhand](../third_party/airhand) 收录了 Airhand v0.4.7 的源码，对应上游提交 [5b96bad](https://github.com/sqlpxc/airhand/commit/5b96bada0501ca107e823cc5407b06b5b8276c0c)。Airhand 按上游的 [MIT 许可证](../third_party/airhand/LICENSE) 分发。

- [桌面客户端与构建配置](../third_party/airhand/client)
- [macOS 的签名和打包配置](../third_party/airhand/client/src-tauri/tauri.macos.conf.json)
- [平台原生的屏幕采集、音频、输入与虚拟显示器](../third_party/airhand/client/src-tauri/src/host)
- [共享的 QUIC 连接和信令](../third_party/airhand/crates/airhand-link)

在 Mac 上准备稳定版 Rust、Node.js 22.18 或以上、CMake 和 Xcode 命令行工具。客户端运行需要 macOS 13 或以上。编译麦克风转发需要 macOS 14.2 或更新的 SDK。将下面的地址和指纹替换为自己的中继信息。SHA-256 指纹可从中继启动日志取得。

```sh
cd third_party/airhand/client
npm ci
export AIRHAND_SERVER='relay.example.com:4433'
export AIRHAND_SERVER_FP='<中继证书的 SHA-256 十六进制指纹>'
npm run tauri build -- --bundles dmg
```

从仓库根目录运行上述命令。安装包位于 `third_party/airhand/client/src-tauri/target/release/bundle/dmg/`。只需要 `.app` 时，可把 `--bundles dmg` 改为 `--bundles app`。原生构建使用运行构建命令的 Mac 的架构。

详细的权限、签名和其他平台构建方式见 [Airhand 上游构建文档](../third_party/airhand/docs/building.zh-CN.md)。
