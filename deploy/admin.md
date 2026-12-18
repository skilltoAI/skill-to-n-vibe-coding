# 东京平台控制台

入口为 https://nvibe.skillto.ai/admin 。在 SkillTo.ai 登记 public 客户端 `skillto-n-vibe-admin`，仅允许 `https://nvibe.skillto.ai/admin/callback` 和 `openid profile`。网关要求签名 ID Token 和实时 userinfo 均为管理员或 Root（10、100），每次管理 API 请求复查 userinfo。会话最长 15 分钟，退出或重启网关后失效。

平台用户和个人设备的权限取交集。新用户登录即用，享有 72 小时中继试用。老账号需要购买或由管理员在「平台用户 → 权限设置」选择档位和月数并确认赠送。「会员记录」可核对生效时间。赠送不发起支付。

## 部署

1. 在 apps/admin 中执行 `npm ci` 和 `npm run build -- --base=/admin/ --outDir=dist/web`。
2. 服务器需有 Python 3.10+、requests、PyJWT 2.13 与 cryptography。将 dist/web 中的 index.html、admin.js 和 deploy 下的 admin_gateway.py、test_admin_gateway.py、admin.caddy 安装至 /opt/skillto-n-vibe/admin，由 root 持有。进入该目录运行 `python3 -B test_admin_gateway.py`。
3. 用 root 在 /etc/skillto-n-vibe 下以 0600 权限创建 admin.env，仅复制 service.env 的 SNV_ADMIN_TOKEN 行。轮换此凭据时同步更新两份文件并重启两个服务。
4. 安装 nvibe-admin.service 至 /etc/systemd/system，执行 `systemctl daemon-reload` 和 `systemctl enable --now nvibe-admin`。端口 8845 和原控制服务的 8844 都只监听回环。
5. 在 nvibe.skillto.ai 的 Caddy 站点块中加入 `import /opt/skillto-n-vibe/admin/admin.caddy`，保留原控制 API 白名单，执行 caddy validate 后重载。确认 /admin 跳转到官网、匿名同源 POST /admin/api/overview 返回 401、/api/v1/admin-overview 返回 404。回退时移除 import 并重载，再停用 nvibe-admin。
