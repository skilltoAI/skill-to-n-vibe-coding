# skillto-n-vibe MCP · en

Use AI access to bind a profile, enable MCP and grant device permissions. * denotes required fields.

## snv_status

Client, login and membership status

requestId (string)

## snv_devices

Device results separate local AI permissions, saved credentialScopes and effectivePermissions. Availability, membership, ports, feature flags and revocations are checked at connection time. Passcodes are never returned.

List authorized devices

scope (all/mine/shared), onlineOnly (boolean), requestId (string)

## snv_device

Inspect one authorized device

deviceId* (string), requestId (string)

## snv_sessions

List automation sessions

deviceId (string), requestId (string)

## snv_open

Open a session with saved credential

deviceId* (string), business* (desktop/terminal/files/upload), route (direct/relay), reuse (boolean), requestId (string)

## snv_reconnect

Reconnect automation session

sessionId* (string), route (direct/relay), requestId (string)

## snv_close

Close automation session

sessionId* (string), requestId (string)

## snv_capabilities

Check granted capabilities and negotiated features

deviceId* (string), sessionId (string), requestId (string)

## snv_control

Acquire or release exclusive AI input

sessionId* (string), action* (acquire/release/status), requestId (string)

## snv_screen

Read authorized remote display

sessionId* (string), displayId (string), maxWidth (integer), quality (integer), format (jpeg/png), region (object), requestId (string)

## snv_displays

List active display streams

sessionId* (string), requestId (string)

## snv_wait

Wait for connection or screen

sessionId* (string), until* (connected/screen-stable/screen-changed), frameId (string), timeoutMs (integer), requestId (string)

## snv_mouse

Use coordinates of returned frame

sessionId* (string), frameId* (string), action* (click/double/move/drag/scroll), x* (integer), y* (integer), button (left/right/middle), toX (integer), toY (integer), deltaY (integer), look (boolean), requestId (string)

## snv_type

Type Unicode into focused control

sessionId* (string), text* (string), look (boolean), requestId (string)

## snv_key

Press chord of DOM keyboard codes

sessionId* (string), keys* (array), look (boolean), requestId (string)

## snv_clipboard

Remote text clipboard, only when available

sessionId* (string), action* (read/write), text (string), requestId (string)

## snv_run

Execute a command on capable peer

sessionId* (string), command* (string), cwd (string), timeoutMs (integer), requestId (string)

## snv_term_send

Send PTY input, include carriage return to submit

sessionId* (string), text* (string), requestId (string)

## snv_term_read

Read bounded PTY output from cursor

sessionId* (string), cursor (integer), requestId (string)

## snv_term_interrupt

Send Ctrl+C to terminal

sessionId* (string), requestId (string)

## snv_files

Operate inside authorized file root

sessionId* (string), action* (list/read/hash/mkdir/rename/delete), path* (string), to (string), requestId (string)

## snv_upload

Start resumable upload

sessionId* (string), localPath* (string), remotePath* (string), resume (boolean), verify (sha256), requestId (string)

## snv_download

Start resumable download

sessionId* (string), localPath* (string), remotePath* (string), resume (boolean), verify (sha256), requestId (string)

## snv_transfer

Manage file transfer task

taskId* (string), action* (status/cancel/resume), requestId (string)

## snv_services

List published services for device

deviceId* (string), requestId (string)

## snv_publish

Publish approved local port for one peer

granteeDeviceId* (string), protocol* (tcp/udp), port* (integer), name* (string), requestId (string)

## snv_unpublish

Withdraw automation publication

deviceId* (string), serviceId* (string), requestId (string)

## snv_mapping

Create with servicePort, entryPort and protocol on loopback only. web translates plain HTTP/1 and WebSocket on TCP. both returns tcp and udp rules, each managed by its own mappingId. Omit legacy serviceId with servicePort. A bound listener does not prove service reachability.

Manage a private TCP or UDP mapping

action* (list/create/start/stop/delete), deviceId (string), mappingId (string), servicePort (1-65535), protocol (tcp/udp/both), web (boolean), serviceId (string), direction (remote_to_local/local_to_remote), entryPort (integer), route (direct/relay), persistent (boolean), requestId (string)

## snv_mapping_test

Check one mapping, never scan

mappingId* (string), requestId (string)

## snv_group

Manage local device groups

action* (create/list/update/delete), groupId (string), name (string), deviceIds (array), requestId (string)

## snv_group_open

Connect to members of a group

groupId* (string), business* (desktop/terminal/files/upload), route (direct/relay), concurrency (integer), onError (continue/stop), requestId (string)

## snv_group_run

Run per-device operations

groupId* (string), action* (status/diagnose/run/services), arguments (object), concurrency (integer), onError (continue/stop), requestId (string)

## snv_group_close

Release group sessions

groupId* (string), requestId (string)

## snv_diagnose

Inspect current peer and route evidence

deviceId* (string), requestId (string)

## snv_task

Inspect, wait for or cancel a task

taskId* (string), action* (status/wait/cancel), timeoutMs (integer), requestId (string)

## snv_permissions

List grants or open local request panel

action* (list/request), deviceId (string), capabilities (array), reason (string), requestId (string)
