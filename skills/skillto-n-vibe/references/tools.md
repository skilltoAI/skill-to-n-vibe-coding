# skillto-n-vibe MCP · zh-CN

客户端 → AI 授权 → 生成接入配置，启用 MCP 并按设备授予所需权限。星号表示必填。

## snv_status

客户端登录及会员状态

requestId (string)

## snv_devices

设备结果包括本机 AI 权限 permissions、已保存口令范围 credentialScopes 及交集 effectivePermissions。连接仍受在线、会员、功能开关、端口和撤权限制。禁止通过 MCP 查看和复制口令。

授权设备列表

scope (all/mine/shared), onlineOnly (boolean), requestId (string)

## snv_device

设备详情

deviceId* (string), requestId (string)

## snv_sessions

自动化会话

deviceId (string), requestId (string)

## snv_open

使用已保存的对应口令建立连接

deviceId* (string), business* (desktop/terminal/files/upload), route (direct/relay), reuse (boolean), requestId (string)

## snv_reconnect

重连或切换线路

sessionId* (string), route (direct/relay), requestId (string)

## snv_close

关闭自动化连接

sessionId* (string), requestId (string)

## snv_capabilities

查询本机授权与对端能力

deviceId* (string), sessionId (string), requestId (string)

## snv_control

申请或交还控制权

sessionId* (string), action* (acquire/release/status), requestId (string)

## snv_screen

获取远程画面

sessionId* (string), displayId (string), maxWidth (integer), quality (integer), format (jpeg/png), region (object), requestId (string)

## snv_displays

查询远程显示器

sessionId* (string), requestId (string)

## snv_wait

等待连接就绪或画面变化

sessionId* (string), until* (connected/screen-stable/screen-changed), frameId (string), timeoutMs (integer), requestId (string)

## snv_mouse

按截图坐标操作鼠标

sessionId* (string), frameId* (string), action* (click/double/move/drag/scroll), x* (integer), y* (integer), button (left/right/middle), toX (integer), toY (integer), deltaY (integer), look (boolean), requestId (string)

## snv_type

输入文本

sessionId* (string), text* (string), look (boolean), requestId (string)

## snv_key

发送单键或组合键

sessionId* (string), keys* (array), look (boolean), requestId (string)

## snv_clipboard

远程文本剪贴板

sessionId* (string), action* (read/write), text (string), requestId (string)

## snv_run

在支持结构化命令的对端执行命令

sessionId* (string), command* (string), cwd (string), timeoutMs (integer), requestId (string)

## snv_term_send

发送交互终端输入，回车提交

sessionId* (string), text* (string), requestId (string)

## snv_term_read

按游标读取终端输出

sessionId* (string), cursor (integer), requestId (string)

## snv_term_interrupt

中断终端任务

sessionId* (string), requestId (string)

## snv_files

授权目录内的文件操作

sessionId* (string), action* (list/read/hash/mkdir/rename/delete), path* (string), to (string), requestId (string)

## snv_upload

断点续传上传

sessionId* (string), localPath* (string), remotePath* (string), resume (boolean), verify (sha256), requestId (string)

## snv_download

断点续传下载

sessionId* (string), localPath* (string), remotePath* (string), resume (boolean), verify (sha256), requestId (string)

## snv_transfer

传输状态、取消、续传

taskId* (string), action* (status/cancel/resume), requestId (string)

## snv_services

查询对端相关服务

deviceId* (string), requestId (string)

## snv_publish

向指定设备发布本机服务

granteeDeviceId* (string), protocol* (tcp/udp), port* (integer), name* (string), requestId (string)

## snv_unpublish

撤回自动化服务

deviceId* (string), serviceId* (string), requestId (string)

## snv_mapping

创建时传 servicePort、entryPort 和 protocol，均限回环地址。web 只转换 TCP 上的明文 HTTP/1 与 WebSocket。both 返回 tcp 和 udp 两条规则，分别用 mappingId 查询、停止和删除。旧 serviceId 与 servicePort 互斥。listener 表示已监听，reachable 为空时未验证业务。

双向映射管理

action* (list/create/start/stop/delete), deviceId (string), mappingId (string), servicePort (1-65535), protocol (tcp/udp/both), web (boolean), serviceId (string), direction (remote_to_local/local_to_remote), entryPort (integer), route (direct/relay), persistent (boolean), requestId (string)

## snv_mapping_test

检查指定映射状态

mappingId* (string), requestId (string)

## snv_group

设备组管理

action* (create/list/update/delete), groupId (string), name (string), deviceIds (array), requestId (string)

## snv_group_open

批量建立业务连接

groupId* (string), business* (desktop/terminal/files/upload), route (direct/relay), concurrency (integer), onError (continue/stop), requestId (string)

## snv_group_run

按设备执行批量任务

groupId* (string), action* (status/diagnose/run/services), arguments (object), concurrency (integer), onError (continue/stop), requestId (string)

## snv_group_close

释放组内会话

groupId* (string), requestId (string)

## snv_diagnose

查看设备线路诊断

deviceId* (string), requestId (string)

## snv_task

异步任务管理

taskId* (string), action* (status/wait/cancel), timeoutMs (integer), requestId (string)

## snv_permissions

查询授权或打开本地授权面板

action* (list/request), deviceId (string), capabilities (array), reason (string), requestId (string)
