# skillto-n-vibe

开发前必读 [技术规范](技术规范.md) 和 [项目协作要求](AGENTS.md)。重要变更须同步更新总规范与相关子规范。

[下载 0.4.7 RC1 预发布版](https://github.com/skilltoAI/skill-to-n-vibe-coding/releases/tag/v0.4.7-rc.1) · [Windows x64](https://github.com/skilltoAI/skill-to-n-vibe-coding/releases/download/v0.4.7-rc.1/skillto-n-vibe_0.4.7_x64-setup.exe) · [Mac Apple Silicon](https://github.com/skilltoAI/skill-to-n-vibe-coding/releases/download/v0.4.7-rc.1/skillto-n-vibe-macos-arm64.dmg) · [Mac Intel](https://github.com/skilltoAI/skill-to-n-vibe-coding/releases/download/v0.4.7-rc.1/skillto-n-vibe-macos-x64.dmg) · [Linux x64 服务端](https://github.com/skilltoAI/skill-to-n-vibe-coding/releases/download/v0.4.7-rc.1/skillto-n-vibe-linux-x64.tar.gz)

首次升级请在两端重新登录。Windows 安装包未签名，macOS 安装包未经 Apple 公证。请核对下方验证记录中的 SHA-256。

基于 Airhand v0.4.7 的 Windows 和 macOS 企业互联试验版，提供远程桌面、远程终端、文件传输及双向 TCP/UDP 端口映射。P2P 与授权中继按业务独立选择。

[构建、部署与联调说明](docs/skillto-n-vibe.md) · [验证记录与校验值](docs/verification.md) · [桌面客户端](apps/desktop) · [管理后台](apps/admin) · [控制及中继服务](services/control) · [网络引擎](crates/network)

当前版本用于隔离联调，尚未通过跨国实测及真实积分验收。Airhand 衍生代码保留上游 [MIT 许可](third_party/airhand/LICENSE)。以下为历史 Go 对照原型，不能替代企业授权通道。

## 自建 TCP 端口映射

程序把访问端的本地端口连到另一端住宅里的固定 TCP 服务。两端使用各自的 libp2p 身份密钥建立加密连接，目标端按 Peer ID 放行。你自己的 VPS 负责协调打洞和中继。

```text
访问端应用 → 127.0.0.1:18080 → 访问端 → 点对点连接或自建中继 → 服务端 → TCP 服务
```

每条本地 TCP 连接对应一条双向 libp2p 流。默认模式先建立可用连接，打洞成功后新流可走直连。每条流使用建立时的路径。强制中继模式适合实测两地运营商线路。

在浏览器打开 [企业网络离线演示](company-network-demo.html)，可以用模拟数据查看线路、端口映射和角色权限。页面独立运行。

Airhand v0.4.7 的客户端及共享依赖源码位于 [third_party/airhand](third_party/airhand)。关于自建中继和 Mac 客户端打包，请参阅 [macOS 构建说明](docs/airhand-macos.md)。

## 编译

需要 Go 1.26。在对应机器上编译，Linux 下可去掉文件名中的 `.exe`。

```powershell
go build -o tcp-tunnel.exe .
go test ./...
```

## 配置三端

以下示例把日本电脑可以访问的 Web 服务映射到中国电脑的 `127.0.0.1:18080`。角色互换时用同样的流程。把示例命令里的大写占位符换成你自己的公网地址和 Peer ID。PowerShell 用 `./tcp-tunnel.exe`，Linux 用 `./tcp-tunnel`。

### 各机器生成身份

在 VPS、服务端和访问端各执行一次。命令打印本机的 Peer ID，再执行一次可查询已有 ID。三台机器各自保管自己的 `identity.key`。

```sh
./tcp-tunnel id --key identity.key
```

### 公网 VPS 启动中继

在 VPS 防火墙开放入站 UDP 和 TCP 4001。中继只接受 `--allow` 列出的 Peer ID，QUIC 用 UDP，TCP 可作为另一种连接中继的传输。

```sh
./tcp-tunnel relay --key identity.key --allow SERVER_PEER_ID,VISITOR_PEER_ID
```

如果 VPS 同时有公网 IPv4 和 IPv6，可将以下参数加到 VPS 命令。住宅端也应填写其网络可达的 VPS 地址。

```text
--listen /ip4/0.0.0.0/udp/4001/quic-v1,/ip4/0.0.0.0/tcp/4001,/ip6/::/udp/4001/quic-v1,/ip6/::/tcp/4001
```

### 服务端指定要共享的服务

服务在另一台同网段设备上时，将 `--target` 改成那台设备的内网地址和端口。日志出现 `relay reservation ready` 后，访问端可以通过 VPS 连接。用 `/dns4/你的域名` 或 `/ip4/公网IP` 表示 VPS 地址。要通过 TCP 接入中继，把两条命令的中继地址里的 `/udp/4001/quic-v1` 改为 `/tcp/4001`。

```sh
./tcp-tunnel serve --key identity.key --allow VISITOR_PEER_ID --target 127.0.0.1:8080 --relay /dns4/RELAY_DOMAIN/udp/4001/quic-v1/p2p/RELAY_PEER_ID
```

### 访问端打开本地端口

```sh
./tcp-tunnel forward --key identity.key --peer SERVER_PEER_ID --listen 127.0.0.1:18080 --relay /dns4/RELAY_DOMAIN/udp/4001/quic-v1/p2p/RELAY_PEER_ID --path auto
```

在访问端打开 [本地映射](http://127.0.0.1:18080)。日志对每条连接显示 `path=direct` 或 `path=relay`。如果服务端已有可达的公网监听地址，可以省略两端的 `--relay`，在访问端传入 `--direct`，值为服务端打印的公网 multiaddr。

## 比较中日直连和中继

先用 `--path auto` 测几次。只把日志显示 `path=direct` 的结果作为直连样本。再重启访问端，将参数改为 `--path relay`，对同一个文件跑同样的请求。Win 上用 `curl.exe` 和 `-o NUL`，Linux 上用 `curl` 和 `-o /dev/null`。

```powershell
curl.exe --fail --silent --show-error -o NUL -w "first_byte=%{time_starttransfer}s total=%{time_total}s bytes_per_second=%{speed_download}\n" http://127.0.0.1:18080/test.bin
```

首字节时间包含应用处理时间，下载速度表示这次单 TCP 连接的实际吞吐。比较时用同一个文件，分别在常用时段和晚间高峰测。要比较两个方向时，交换访问端和服务端再测。
