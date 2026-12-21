use super::*;
fn snapshot() -> V {
    CLIENT.lock().unwrap().snapshot.clone()
}
fn same(x: &Ctx, y: &Ctx) -> bool {
    x.account == y.account && x.profile == y.profile
}
fn items(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn number(v: &V, k: &str) -> Result<u16> {
    u16::try_from(v[k].as_u64().context("INVALID_PORT")?).context("INVALID_PORT")
}
fn peer(v: &V, d: &str) -> Result<V> {
    let i = items(&v["devices"])
        .iter()
        .find(|i| i["id"] == d)
        .context("DEVICE_UNAVAILABLE")?;
    Ok(
        json!({"deviceId":d,"name":i["name"],"platform":i["platform"],"online":now().saturating_sub(i["last_seen"].as_u64().unwrap_or(0))<15,"ownership":if i["mine"]==1{"mine"}else{"shared"}}),
    )
}
fn services(v: &V, d: &str) -> Vec<V> {
    items(&v["services"])
        .iter()
        .filter(|i| {
            (i["owner"] == v["id"] && i["grantee"] == d)
                || (i["grantee"] == v["id"] && i["owner"] == d)
        })
        .cloned()
        .collect()
}
fn cap(k: &str) -> Result<&'static str> {
    Ok(match k {
        "files" => "files.read",
        "upload" => "files.write",
        "terminal" => "terminal",
        "desktop" => "screen",
        "forward" | "reverse" => k_to_cap(k),
        _ => bail!("INVALID_ARGUMENT"),
    })
}
fn k_to_cap(k: &str) -> &'static str {
    if k == "forward" { "forward" } else { "reverse" }
}
fn live(x: &Ctx, id: &str) -> Result<Live> {
    let l = LIVE
        .lock()
        .unwrap()
        .get(id)
        .cloned()
        .context("SESSION_CLOSED")?;
    ensure!(
        same(x, &l.x) && (l.x.owner == x.owner || l.persistent),
        "SESSION_CLOSED"
    );
    ensure!(
        allowed(x, &l.device, cap(&l.kind)?)?["revision"] == l.revision,
        "AUTH_CHANGED"
    );
    ensure!(
        CLIENT.lock().unwrap().active.contains_key(id),
        "SESSION_CLOSED"
    );
    Ok(l)
}
fn info(l: &Live) -> V {
    json!({"sessionId":l.id,"deviceId":l.device,"business":l.kind,"route":l.route,"mappingId":l.rule,"state":"connected"})
}
static OPEN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
async fn connect_peer(x: &Ctx, a: &V) -> Result<V> {
    let _guard = OPEN.lock().await;
    let d = field(a, "deviceId")?;
    let k = if a["mappingId"].is_string() {
        match field(a, "direction")? {
            "remote_to_local" => "forward",
            "local_to_remote" => "reverse",
            _ => bail!("INVALID_DIRECTION"),
        }
    } else {
        let k = field(a, "business")?;
        ensure!(matches!(k, "desktop" | "terminal" | "files" | "upload"));
        k
    };
    let g = allowed(x, d, cap(k)?)?;
    let r = a["route"].as_str().unwrap_or(field(&g, "route")?);
    ensure!(
        has(&g, "routes", r) && matches!(r, "relay" | "direct"),
        "ROUTE_DENIED"
    );
    let v = snapshot();
    let plan = &v["membership"]["plan"];
    ensure!(
        plan == "relay" || plan == "direct" && r == "direct",
        "MEMBERSHIP_REQUIRED"
    );
    let rule = a["mappingId"].as_str().unwrap_or("");
    let persistent = !rule.is_empty() && a["persistent"] == true;
    let mut entry = 0;
    let mut svc = None;
    if !rule.is_empty() {
        let s = if !a["servicePort"].is_null() {
            ensure!(a["serviceId"].is_null(), "AMBIGUOUS_SERVICE");
            let port = number(a, "servicePort")?;
            let proto = field(a, "protocol")?;
            ensure!(
                matches!(proto, "tcp" | "udp") && (a["web"] != true || proto == "tcp"),
                "INVALID_PROTOCOL"
            );
            let mode = if a["web"] == true { "http" } else { "raw" };
            json!({"id":format!("inline:{proto}:{port}:{mode}"),"port":port,"protocol":proto})
        } else {
            let id = field(a, "serviceId")?;
            let s = services(&v, d)
                .into_iter()
                .find(|s| s["id"] == id)
                .context("SERVICE_UNAVAILABLE")?;
            ensure!((s["owner"] == d) == (k == "forward"), "SERVICE_UNAVAILABLE");
            s
        };
        entry = number(a, "entryPort")?;
        ensure!(
            has(&g, "protocols", field(&s, "protocol")?)
                && port_ok(g["entries"].as_str().unwrap_or(""), entry)
                && port_ok(g["ports"].as_str().unwrap_or(""), number(&s, "port")?),
            "PORT_NOT_ALLOWED"
        );
        ensure!(
            !persistent || has(&g, "caps", "persistent"),
            "DEVICE_PERMISSION_REQUIRED"
        );
        svc = Some(s);
    }
    if let Some(l) = LIVE
        .lock()
        .unwrap()
        .values()
        .find(|l| {
            same(&l.x, x)
                && l.device == d
                && l.kind == k
                && l.rule == rule
                && l.route == r
                && (l.persistent || l.x.owner == x.owner)
                && l.revision == g["revision"]
                && CLIENT.lock().unwrap().active.contains_key(&l.id)
        })
        .cloned()
    {
        if a["reuse"] != false {
            return Ok(info(&l));
        }
    }
    let auth = auth()?;
    let spec = match &svc {
        Some(s) => Some((field(s, "protocol")?, number(s, "port")?)),
        None => None,
    };
    let (slot, pwd) = match access::peer(&auth, d, k, spec) {
        Ok(pair) => pair,
        Err(_)
            if CLIENT.lock().unwrap().snapshot["pairVersion"] != 3
                && a["serviceId"].is_string()
                && a["servicePort"].is_null()
                && svc.is_some() =>
        {
            let raw = saved(&peer_key(&auth, d, k)?)?.context("PASSWORD_REQUIRED")?;
            serde_json::from_str(&raw)?
        }
        Err(_) => bail!("PASSWORD_REQUIRED"),
    };
    let svc = svc.as_ref().map(|s| &s["id"]);
    ensure!(credential_allows(&slot, k), "PASSWORD_REQUIRED");
    let request = serde_json::from_value(
        json!({"target":d,"kind":k,"route":r,"confirm":r=="relay","credential":slot,"service":svc,"entry":entry}),
    )?;
    let res = launch(auth.clone(), request, pwd, false).await?;
    let id = field(&res, "id")?.to_string();
    if (x.owner == "restore" && get(x, "mapping", rule).ok().as_ref() != Some(a))
        || allowed(x, d, cap(k)?).map_or(true, |curr| curr["revision"] != g["revision"])
    {
        let _ = auth.call("stop", &json!({"id":id})).await;
        bail!("AUTH_CHANGED")
    }
    let l = Live {
        x: x.clone(),
        id: id.clone(),
        device: d.into(),
        kind: k.into(),
        route: r.into(),
        rule: rule.into(),
        persistent,
        revision: g["revision"].clone(),
        features: res["extension"] == true,
        lease: 0,
    };
    LIVE.lock().unwrap().insert(id.clone(), l.clone());
    if matches!(k, "terminal" | "desktop") {
        panel(&x.app);
        tokio::time::sleep(Duration::from_millis(700)).await;
        if let Err(e) = web(
            x,
            "open",
            &id,
            &json!({"kind":k,"connection":res,"route":r}),
        )
        .await
        {
            stop_where(|s| s.id == id).await;
            return Err(e);
        }
    }
    Ok(info(&l))
}
async fn mapping(x: &Ctx, a: &V) -> Result<V> {
    if a["action"] == "create" && a["protocol"] == "both" {
        ensure!(a["servicePort"].is_number(), "SERVICE_PORT_REQUIRED");
        let mut child = a.clone();
        child["protocol"] = json!("tcp");
        let tcp = mapping_one(x, &child).await?;
        child["protocol"] = json!("udp");
        child["web"] = json!(false);
        match mapping_one(x, &child).await {
            Ok(udp) => return Ok(json!({"tcp":tcp,"udp":udp})),
            Err(e) => {
                mapping_one(x, &json!({"action":"delete","mappingId":tcp["mappingId"]})).await?;
                return Err(e);
            }
        }
    }
    mapping_one(x, a).await
}
async fn mapping_one(x: &Ctx, a: &V) -> Result<V> {
    let op = field(a, "action")?;
    if op == "list" {
        return Ok(json!({"rules":list(x,"mapping")?}));
    }
    let mut r = if op == "create" {
        let mut r = a.clone();
        r["mappingId"] = json!(nonce());
        r["active"] = json!(true);
        r
    } else {
        get(x, "mapping", field(a, "mappingId")?)?
    };
    let id = field(&r, "mappingId")?.to_owned();
    ensure!(
        r["persistent"] == true || op == "create" || r["owner"] == x.owner,
        "NOT_FOUND"
    );
    if matches!(op, "delete" | "stop") {
        r["active"] = json!(false);
        if op == "delete" {
            remove(x, "mapping", &id)?;
        } else {
            save(x, "mapping", &id, &r)?;
        }
        stop_where(|s| s.rule == id && same(x, &s.x)).await;
        return Ok(json!({"stopped":true}));
    }
    ensure!(matches!(op, "start" | "create"));
    r["owner"] = json!(x.owner);
    r["active"] = json!(true);
    let result = connect_peer(x, &r).await?;
    r["route"] = result["route"].clone();
    r["revision"] = allowed(x, field(&r, "deviceId")?, "")?["revision"].clone();
    if let Err(e) = save(x, "mapping", &id, &r) {
        stop_where(|s| s.rule == id && same(x, &s.x)).await;
        return Err(e);
    }
    Ok(result)
}
pub(super) async fn maintain(app: AppHandle) {
    loop {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let Ok(account) = account() else {
            stop_where(|_| true).await;
            continue;
        };
        stop_where(|s| {
            s.x.account != account
                || !CLIENT.lock().unwrap().active.contains_key(&s.id)
                || allowed(&s.x, &s.device, "").map_or(true, |g| g["revision"] != s.revision)
        })
        .await;
        for p in ["codex", "cursor", "claude", "workbuddy", "custom"] {
            let x = Ctx {
                account: account.clone(),
                profile: p.into(),
                owner: "restore".into(),
                app: app.clone(),
            };
            for s in list(&x, "withdraw").unwrap_or_default() {
                if let (Ok(a), Ok(id)) = (auth(), field(&s, "id")) {
                    if a.call("unpublish", &json!({"id":id})).await.is_ok() {
                        let _ = remove(&x, "withdraw", id);
                        let _ = remove(&x, "publication", id);
                    }
                }
            }
            if !enabled() {
                continue;
            }
            for mut r in list(&x, "mapping").unwrap_or_default() {
                if r["persistent"] != true
                    || r["active"] != true
                    || r["retry"].as_u64().unwrap_or(0) > now()
                    || LIVE
                        .lock()
                        .unwrap()
                        .values()
                        .any(|l| l.rule == r["mappingId"])
                {
                    continue;
                }
                let Some(d) = r["deviceId"].as_str() else {
                    continue;
                };
                if peer(&snapshot(), d).map_or(true, |i| i["online"] != true)
                    || allowed(&x, d, "").map_or(true, |g| g["revision"] != r["revision"])
                {
                    continue;
                }
                let Ok(id) = field(&r, "mappingId").map(str::to_owned) else {
                    continue;
                };
                if connect_peer(&x, &r).await.is_err()
                    && get(&x, "mapping", &id).ok().as_ref() == Some(&r)
                {
                    let count = r["attempts"].as_u64().unwrap_or(0) + 1;
                    r["attempts"] = json!(count);
                    r["retry"] = json!(now() + 60);
                    if count >= 3 {
                        r["active"] = json!(false)
                    }
                    let _ = save(&x, "mapping", &id, &r);
                }
            }
        }
    }
}

struct Job {
    x: Ctx,
    device: String,
    sid: String,
    result: V,
    abort: Option<tokio::task::AbortHandle>,
    args: V,
}
static TASK: LazyLock<Mutex<HashMap<String, Job>>> = LazyLock::new(Default::default);
pub(super) fn tasks(x: &Ctx) -> Vec<V> {
    TASK.lock()
        .unwrap()
        .iter()
        .filter(|(_, j)| same(x, &j.x))
        .map(|(id, j)| json!({"id":id,"state":j.result["state"]}))
        .collect()
}
fn cancel(j: &mut Job) {
    if let Some(h) = j.abort.take() {
        h.abort();
        j.result = json!({"state":"cancelled"})
    }
}
pub(super) fn cancel_all(scope: Option<(&Ctx, &str)>) {
    for j in TASK.lock().unwrap().values_mut() {
        if scope.is_none_or(|(x, d)| same(x, &j.x) && j.device == d) {
            cancel(j)
        }
    }
}
pub(super) fn cancel_session(id: &str) {
    for j in TASK.lock().unwrap().values_mut() {
        if j.sid == id {
            cancel(j)
        }
    }
}
fn transfer(x: &Ctx, l: &Live, a: &V) -> Result<V> {
    let op = if l.kind == "files" {
        "download"
    } else {
        ensure!(l.kind == "upload");
        "upload"
    };
    let id = nonce();
    let key = id.clone();
    let app = x.app.clone();
    let sid = l.id.clone();
    let req = json!({"id":sid,"request":{"op":op,"local":field(a,"localPath")?,"path":field(a,"remotePath")?}});
    let mut jobs = TASK.lock().unwrap();
    jobs.retain(|_, j| j.abort.is_some() || j.args["expires"].as_u64().unwrap_or(0) > now());
    ensure!(jobs.len() < 256, "TASK_LIMIT");
    let h = tokio::spawn(async move {
        let result = dispatch(app, "file", req).await;
        if let Some(j) = TASK.lock().unwrap().get_mut(&key) {
            if j.abort.take().is_some() {
                j.result = match result {
                    Ok(v) if v["sha256"].is_string() => json!({"state":"completed","manifest":v}),
                    _ => json!({"state":"failed"}),
                }
            }
        }
    });
    let mut args = a.clone();
    args["expires"] = json!(now() + 3600);
    jobs.insert(
        id.clone(),
        Job {
            x: x.clone(),
            device: l.device.clone(),
            sid: l.id.clone(),
            result: json!({"state":"running"}),
            abort: Some(h.abort_handle()),
            args,
        },
    );
    Ok(json!({"taskId":id,"state":"running"}))
}
async fn task(x: &Ctx, a: &V) -> Result<V> {
    let deadline = now() + a["timeoutMs"].as_u64().unwrap_or(10000).min(30000) / 1000;
    loop {
        {
            let mut jobs = TASK.lock().unwrap();
            let j = jobs.get_mut(field(a, "taskId")?).context("NOT_FOUND")?;
            ensure!(same(&j.x, x));
            allowed(x, &j.device, "")?;
            if a["action"] == "cancel" {
                cancel(j)
            }
            if a["action"] == "resume" {
                ensure!(j.abort.is_none() && j.result["state"] != "completed");
                let l = live(x, &j.sid)?;
                let args = j.args.clone();
                drop(jobs);
                return transfer(x, &l, &args);
            }
            if a["action"] != "wait" || j.abort.is_none() || now() >= deadline {
                return Ok(j.result.clone());
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
async fn group(x: &Ctx, t: &str, a: &V) -> Result<V> {
    if t == "snv_group" {
        let op = field(a, "action")?;
        if op == "list" {
            return Ok(json!({"groups":list(x,"group")?}));
        }
        let id = if op == "create" {
            nonce()
        } else {
            field(a, "groupId")?.to_owned()
        };
        if op == "delete" {
            remove(x, "group", &id)?;
            return Ok(json!({}));
        }
        let members = items(&a["deviceIds"]);
        ensure!((1..=32).contains(&members.len()));
        let mut seen = HashSet::new();
        for d in members {
            let d = d.as_str().context("INVALID_DEVICE")?;
            ensure!(seen.insert(d));
            allowed(x, d, "")?;
        }
        let g = json!({"groupId":id,"name":field(a,"name")?,"deviceIds":members});
        save(x, "group", &id, &g)?;
        return Ok(g);
    }
    let id = field(a, "groupId")?;
    let g = get(x, "group", id)?;
    if t == "snv_group_close" {
        for s in list(x, "member")? {
            if s["group"] == id {
                stop_where(|l| l.id == s["sid"] && l.x.owner == x.owner).await;
                remove(x, "member", field(&s, "sid")?)?;
            }
        }
        return Ok(json!({}));
    }
    use futures_util::{StreamExt, stream};
    let peers = items(&g["deviceIds"]).to_vec();
    let mut pending = stream::iter(peers)
        .map(|d| async move {
            let r: Result<V> = async {
                let device = d.as_str().context("INVALID_DEVICE")?;
                allowed(x, device, "")?;
                if t == "snv_group_open" {
                    let mut q = a.clone();
                    q["deviceId"] = d.clone();
                    q["reuse"] = json!(false);
                    let v = connect_peer(x, &q).await?;
                    let sid = field(&v, "sessionId")?;
                    save(x, "member", sid, &json!({"group":id,"device":d,"sid":sid}))?;
                    return Ok(v);
                }
                if a["action"] == "services" {
                    return Ok(json!(services(&snapshot(), device)));
                }
                if a["action"] == "run" {
                    let m = list(x, "member")?
                        .into_iter()
                        .find(|m| m["group"] == id && m["device"] == d)
                        .context("SESSION_CLOSED")?;
                    let l = live(x, field(&m, "sid")?)?;
                    return operate(x, &l, "snv_run", &a["arguments"]).await;
                }
                peer(&snapshot(), device)
            }
            .await;
            match r {
                Ok(v) => json!({"deviceId":d,"ok":true,"data":v}),
                Err(_) => json!({"deviceId":d,"ok":false}),
            }
        })
        .buffer_unordered(if a["onError"] == "stop" {
            1
        } else {
            a["concurrency"].as_u64().unwrap_or(3).clamp(1, 8) as usize
        });
    let mut out = vec![];
    while let Some(v) = pending.next().await {
        let stop = v["ok"] == false && a["onError"] == "stop";
        out.push(v);
        if stop {
            break;
        }
    }
    Ok(json!({"members":out}))
}
async fn operate(x: &Ctx, l: &Live, t: &str, a: &V) -> Result<V> {
    let id = &l.id;
    match t {
        "snv_files" => {
            let op = field(a, "action")?;
            ensure!(
                match op {
                    "read" | "hash" | "list" => l.kind == "files",
                    "delete" => l.kind == "upload" && allowed(x, &l.device, "delete").is_ok(),
                    "mkdir" | "rename" => l.kind == "upload",
                    _ => false,
                },
                "DEVICE_PERMISSION_REQUIRED"
            );
            let r = dispatch(
                x.app.clone(),
                "file",
                json!({"id":id,"request":{"op":op,"path":field(a,"path")?,"to":a["to"]}}),
            )
            .await?;
            ensure!(r["error"].is_null(), "PATH_NOT_ALLOWED");
            ensure!(
                op != "read" || r["text"].is_string(),
                "PEER_UPGRADE_REQUIRED"
            );
            return Ok(r);
        }
        "snv_upload" | "snv_download" => {
            ensure!(
                (t == "snv_upload" && l.kind == "upload")
                    || (t == "snv_download" && l.kind == "files")
            );
            return transfer(x, l, a);
        }
        "snv_control" => {
            ensure!(l.kind == "desktop");
            allowed(x, &l.device, "input")?;
            let mut all = LIVE.lock().unwrap();
            if a["action"] == "acquire" {
                ensure!(
                    !all.values()
                        .any(|s| s.id != l.id && s.device == l.device && s.lease > now()),
                    "CONTROL_BUSY"
                );
            }
            let s = all.get_mut(id).context("SESSION_CLOSED")?;
            if a["action"] == "acquire" {
                s.lease = now() + 60
            } else if a["action"] == "release" {
                s.lease = 0
            }
            return Ok(json!({"until":s.lease,"held":s.lease>now()}));
        }
        "snv_mouse" | "snv_type" | "snv_key" => {
            ensure!(l.kind == "desktop" && l.lease > now(), "CONTROL_REQUIRED");
            allowed(x, &l.device, "input")?;
            LIVE.lock()
                .unwrap()
                .get_mut(id)
                .context("SESSION_CLOSED")?
                .lease = now() + 60;
        }
        "snv_term_send" | "snv_term_read" | "snv_term_interrupt" => ensure!(l.kind == "terminal"),
        "snv_run" | "snv_clipboard" => return super::media::command(x, l, t, a).await,
        "snv_screen" | "snv_displays" | "snv_wait" => ensure!(l.kind == "desktop"),
        _ => bail!("UNSUPPORTED_CAPABILITY"),
    }
    web(x, t, id, a).await
}

pub(super) async fn handle(x: &Ctx, t: &str, a: &V, id: &str) -> Result<V> {
    if x.profile == "happy" {
        ensure!(enabled(), "MCP_DISABLED");
        ensure!(account()? == x.account, "LOGIN_REQUIRED");
        let op = t.strip_prefix("snv_vibe_").context("PERMISSION_DENIED")?;
        let mut reply=crate::company::vibe_client::request(op,a).await?;
        if op=="presence" {
            reply["accountKey"]=json!(x.account);
            reply["selfDeviceId"]=auth()?.session["id"].clone();
        }
        return Ok(reply);
    }
    ensure!(!t.starts_with("snv_vibe_"), "PERMISSION_DENIED");
    if t == "snv_status" {
        let v = snapshot();
        return Ok(
            json!({"enabled":enabled(),"signed":auth().is_ok(),"deviceId":v["id"],"membership":v["membership"]}),
        );
    }
    if t == "snv_permissions" && a["action"] == "request" {
        panel(&x.app);
        return Ok(json!({"pending":true}));
    }
    ensure!(enabled(), "MCP_DISABLED");
    ensure!(
        !x.account.is_empty() && account()? == x.account,
        "LOGIN_REQUIRED"
    );
    let mut v = snapshot();
    if matches!(
        t,
        "snv_devices" | "snv_permissions" | "snv_device" | "snv_capabilities" | "snv_diagnose"
    ) {
        access::summary(&auth()?, &mut v)?;
    }
    let describe = |i: &mut V, g: &V, d: &str| {
        i["permissions"] = g["caps"].clone();
        let access = &v["access"][d];
        i["credentialScopes"] = access["caps"].clone();
        i["effectivePermissions"] = json!(
            items(&g["caps"])
                .iter()
                .filter(|c| {
                    let key = match c.as_str().unwrap_or_default() {
                        "screen" | "input" | "clipboard.read" | "clipboard.write" => "desktop",
                        "terminal" | "exec" => "terminal",
                        "files.read" => "files",
                        "files.write" | "delete" => "upload",
                        "forward" | "reverse" | "persistent" => "mapping",
                        "publish" => return true,
                        _ => return false,
                    };
                    has(access, "caps", key)
                })
                .collect::<Vec<_>>()
        );
    };

    let d = a["deviceId"].as_str().unwrap_or("");
    ensure!(
        db()?.execute(
            "INSERT OR IGNORE INTO mutations VALUES(?,?,?,unixepoch())",
            params![x.account, x.profile, hash(id)]
        )? == 1,
        "DUPLICATE_REQUEST"
    );
    match t {
        "snv_devices" | "snv_permissions" => {
            let mut out = vec![];
            for g in grants(x)? {
                let d = field(&g, "deviceId")?;
                if allowed(x, d, "").is_err() {
                    continue;
                }
                let mut i = peer(&v, d)?;
                if a["onlineOnly"] == true && i["online"] != true {
                    continue;
                }
                if a["scope"].is_string() && a["scope"] != "all" && a["scope"] != i["ownership"] {
                    continue;
                }
                describe(&mut i, &g, d);
                i["routes"] = g["routes"].clone();
                out.push(i)
            }
            Ok(json!({"devices":out}))
        }
        "snv_device" | "snv_capabilities" | "snv_diagnose" => {
            let g = allowed(x, d, "")?;
            let mut i = peer(&v, d)?;
            describe(&mut i, &g, d);
            i["routes"] = g["routes"].clone();
            i["rttMs"] = V::Null;
            if let Some(sid) = a["sessionId"].as_str() {
                let l = live(x, sid)?;
                ensure!(l.device == d);
                i["route"] = json!(l.route);
                i["extension"] = json!(l.features);
            }
            Ok(i)
        }
        "snv_services" => {
            allowed(x, d, "")?;
            Ok(json!({"services":services(&v,d)}))
        }
        "snv_publish" => {
            let d = field(a, "granteeDeviceId")?;
            let g = allowed(x, d, "publish")?;
            ensure!(
                has(&g, "protocols", field(a, "protocol")?)
                    && port_ok(g["ports"].as_str().unwrap_or(""), number(a, "port")?),
                "PORT_NOT_ALLOWED"
            );
            let res=auth()?.call("publish",&json!({"name":field(a,"name")?,"grantee":d,"port":a["port"],"protocol":a["protocol"]})).await?;
            let id = field(&res, "id")?;
            let row = json!({"id":id,"deviceId":d});
            save(x, "publication", id, &row)?;
            if allowed(x, d, "publish").is_err() {
                save(x, "withdraw", id, &row)?;
                bail!("AUTH_CHANGED")
            }
            Ok(json!({"serviceId":id}))
        }
        "snv_unpublish" => {
            allowed(x, d, "publish")?;
            let id = field(a, "serviceId")?;
            ensure!(get(x, "publication", id)?["deviceId"] == d);
            let r = auth()?.call("unpublish", &json!({"id":id})).await?;
            remove(x, "publication", id)?;
            Ok(r)
        }
        "snv_mapping" => mapping(x, a).await,
        "snv_mapping_test" => {
            let r = get(x, "mapping", field(a, "mappingId")?)?;
            allowed(x, field(&r, "deviceId")?, "")?;
            let l = LIVE
                .lock()
                .unwrap()
                .values()
                .find(|l| same(x, &l.x) && l.rule == r["mappingId"])
                .cloned()
                .context("SESSION_CLOSED")?;
            let s = live(x, &l.id)?;
            let bound = s.kind == "forward" || r["servicePort"].is_number();
            Ok(
                json!({"route":s.route,"entryPort":r["entryPort"],"listener":if bound{"bound"}else{"unknown"},"reachable":V::Null}),
            )
        }
        "snv_sessions" => Ok(
            json!({"sessions":LIVE.lock().unwrap().values().filter(|s|same(x,&s.x)&&(s.persistent||s.x.owner==x.owner)&&(d.is_empty()||s.device==d)).map(info).collect::<Vec<_>>()}),
        ),
        "snv_task" | "snv_transfer" => task(x, a).await,
        "snv_open" => connect_peer(x, a).await,
        t if t.starts_with("snv_group") => group(x, t, a).await,
        _ => {
            let l = live(x, field(a, "sessionId")?)?;
            if matches!(t, "snv_close" | "snv_reconnect") {
                ensure!(l.rule.is_empty(), "USE_MAPPING");
                stop_where(|s| s.id == l.id).await;
                if t == "snv_close" {
                    return Ok(json!({"closed":true}));
                }
                return connect_peer(x,&json!({"deviceId":l.device,"business":l.kind,"route":a["route"].as_str().unwrap_or(&l.route)})).await;
            }
            operate(x, &l, t, a).await
        }
    }
}
#[test]
fn port_ranges() {
    assert!(port_ok("80,3000-3010", 3010));
    assert!(!port_ok("80,3000-3010", 3011));
    assert!(!port_ok("0-65535", 22));
}
