# skillto-n-vibe 联调记录（2026-12-17）

## 安装包

客户端基于 Airhand v0.4.7。Windows x64 NSIS 未签名。macOS 13+ 的两个 DMG 使用 ad hoc 配置，无 Developer ID、公证或真机首启验证。macOS [构建记录](https://github.com/skilltoAI/skill-to-n-vibe-coding/actions/runs/50016099014)对应提交 db2ae20。已核对两个下载压缩包的 GitHub 摘要，并检查 DMG 的 UDIF 尾部标记。安装包存放于构建机的 release 目录，未随源码发布。

| 产物 | SHA-256 |
| --- | --- |
| skillto-n-vibe_0.4.7_x64-setup.exe | 8d1b3d1138c5bd04e93a71fa269f96027986c5920cde0353d52be1fd4933d105 |
| skillto-n-vibe-macos-arm64.dmg | a5fbf11e9834f5301313faea07ddaa325ba1bcb19fecd9fad3f730e1419285fa |
| skillto-n-vibe-macos-x64.dmg | 0183775fbc97172aa40e950717bdec33d865116cec383dea194587215296f649 |
| skillto-n-vibe-linux-x64.tar.gz | 2589d2aae3b17b66a88a5e21f2e6db6b8dcc92019b248c26d90e0f9f9a0e7321 |

## 测试结果

| 环境 | 操作 | 结果 |
| --- | --- | --- |
| Windows | 根目录运行 `cargo test --workspace --locked` | 301 通过，0 失败。1 个可选性能基准和 2 个文档示例按原配置跳过 |
| Windows | apps/desktop 运行 `npm test` | 190 通过，0 失败 |
| Windows | apps/admin 运行 `npm run build` | 类型检查与构建通过，产物已嵌入 Linux 服务 |
| Windows | `go test ./...` | 历史原型测试通过，使用 Go 缓存 |
| 真实控制服务与本机模拟 OIDC | 桌面登录库执行发现、授权码兑换、PKCE S256、JWKS 签名校验和设备注册 | 同一身份重复登录得到同一设备号，第二台需审批。撤销设备只影响这一台，禁用用户后已有与新增设备都无法登录 |
| 本机 QUIC 与隔离钱包 | 直连、中继、正向、反向、TCP、UDP 的 8 种组合 | 全部往返一致，直连中继字节为零。错误口令、未发布服务及未确认的中继均遭拒绝 |
| 本机 QUIC 桌面桥 | 发送模拟输入与视频数据报，经加密中继双向传输 | 桌面类别只计入发起账号。未采集真实桌面，未测帧率 |
| 本机 SQLite | 双设备竞争同一 100 MB 总额度、跨会话余量、恢复已持久化计量 | 仅一台获批使用该额度，共结算 1 积分。连续两次重启未重复累计 |
| 本机加密传输 | 启用 `SNV_LARGE_TEST=1` 执行 encrypted_resume | 1,073,741,824 字节测试文件断点续传，SHA-256 一致。文件为开头含 sample 的稀疏测试数据 |
| 东京 Linux | 包与可执行文件摘要、健康检查、SSH 本地转发、后台资源下载 | 均通过。数据库备份后从版本 1 迁移到版本 2，SQLite 完整性检查通过。无凭据访问管理接口为 403，携管理凭据成功 |

大文件摘要为 `97b88d6feb1860512481332c1c95f21b8cddb5e945a5d094e8204169d8545d59`。上述回环测试不能推断中日线路速度。

## 可复现条件与未验收项

- 使用 Node.js 24 与 Rust。登录集成测试用临时内存数据库并短时监听 127.0.0.1 的 38179 端口，需与其他桌面登录错开。测试签名密钥在进程内生成，不访问官网钱包。
- 旧 Airhand 内层的自动选路由外层授权通道取代。嵌入式代理测试现在检查内层不会自行切到直连，且桌面授权不能用于独立设备操作。原始测试保存在 third_party/airhand 中。
- 东京新服务的 8844/TCP、4434/UDP 仅绑定回环地址，原 Airhand 独立运行。SSH 端口转发可供管理员使用，不承载客户端 UDP 业务。平台尚无可直接使用的隔离 issuer、在线测试钱包或预留域名。未发布生产环境，未扣真实积分。
- 尚需验证外部 HTTPS、真实 OIDC 与钱包、双机互控和双向文件操作。中日住宅网络吞吐、晚高峰帧率、多用户性能、24 小时故障恢复和中继计量断电边界待测。详见[部署及验收步骤](skillto-n-vibe.md)。
