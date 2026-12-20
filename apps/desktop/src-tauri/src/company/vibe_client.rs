use super::*;
use snv_vibe::Host;
pub(super) static CLAUDE_LIST: Mutex<Option<(V, Vec<V>)>> = Mutex::new(None);
static HOST: Mutex<Option<Arc<Host>>> = Mutex::new(None);
fn claude_adapter() -> Result<snv_vibe::claude::Adapter> {
    let paths: &[&str] = if cfg!(windows) {
        &[r"C:\Program Files\nodejs\node.exe"]
    } else if cfg!(target_os = "macos") {
        &["/opt/homebrew/bin/node", "/usr/local/bin/node"]
    } else {
        &[]
    };
    let node = paths
        .into_iter()
        .map(std::path::PathBuf::from)
        .find(|p| p.is_file())
        .context("UNSUPPORTED")?;
    let dir = config::path()
        .context("config")?
        .with_file_name("vibe-claude");
    let script = dir.join("claude.mjs");
    ensure!(
        std::fs::read(&script)? == include_bytes!("../../../../../crates/vibe/adapter/claude.mjs"),
        "UNSUPPORTED"
    );
    ensure!(
        dir.join("node_modules/@anthropic-ai/claude-agent-sdk/package.json")
            .is_file(),
        "UNSUPPORTED"
    );
    snv_vibe::claude::Adapter::new(node, vec![script.to_str().context("UNSUPPORTED")?.into()])
}
fn provider() -> Result<Arc<Host>> {
    let mut cache = HOST.lock().unwrap();
    if let Some(host) = cache.as_ref() {
        return Ok(host.clone());
    }
    let host = Host::with_adapter(
        &config::path()
            .context("config")?
            .with_file_name("vibe.sqlite"),
        local_vibe::trusted("codex").unwrap_or_default(),
        claude_adapter().ok(),
    )?;
    *cache = Some(host.clone());
    Ok(host)
}
pub(super) fn notice() -> Option<V> {
    HOST.lock()
        .unwrap()
        .as_ref()
        .and_then(|h| h.isolation_notice())
}
pub(super) fn approvals() -> Vec<V> {
    HOST.lock()
        .unwrap()
        .as_ref()
        .map(|h| h.pending())
        .unwrap_or_default()
}
pub(super) fn approve(data: &V) -> Result<V> {
    let c = CLIENT.lock().unwrap();
    ensure!(
        c.snapshot["enabled"] == true
            && c.snapshot["ownerPolicy"]
                .as_u64()
                .or_else(|| c.snapshot["policy"].as_u64())
                .unwrap_or(0)
                & VIBE_HOST as u64
                != 0,
        "AUTH_CHANGED"
    );
    HOST.lock()
        .unwrap()
        .as_ref()
        .context("AUTH_CHANGED")?
        .decide(field(data, "token")?, data["allow"] == true)?;
    Ok(json!({}))
}
pub(super) fn shutdown() {
    *CLAUDE_LIST.lock().unwrap() = None;
    if let Some(h) = HOST.lock().unwrap().take() {
        h.shutdown();
    }
}
pub(super) fn revoke(id: &str) -> Result<()> {
    if let Some(h) = HOST.lock().unwrap().as_ref() {
        h.revoke(id)?;
    }
    Ok(())
}
fn rows(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(super) async fn models(tool: &str) -> Result<Vec<V>> {
    if tool == "antigravity" {
        let mut data = snv_vibe::acp::probe(&local_vibe::trusted("antigravity")?).await?;
        return Ok(serde_json::from_value(data["models"].take())?);
    }
    if tool == "claude" {
        return claude_adapter()?.models().await;
    }
    ensure!(tool == "codex", "UNSUPPORTED");
    snv_vibe::codex::models(&local_vibe::trusted("codex")?)
        .await
        .map_err(|_| anyhow::anyhow!("Codex App Server · model/list unavailable"))
}
fn snapshot(v: &V) -> Result<Vec<V>> {
    let mut projects = Vec::new();
    let tool = field(v, "toolId")?;
    let mut index = HashMap::new();
    for p in rows(&v["projects"]) {
        let offset = p["offset"].as_u64().unwrap_or(0);
        if !index.contains_key(&offset) {
            let page = vibe_history::read(&json!({"tool":tool,"offset":offset}))?;
            index.insert(offset, page);
        }
        let mut project = rows(&index[&offset]["items"])
            .iter()
            .find(|x| x["key"] == p["key"] && x["path"] == p["path"])
            .context("项目已变动，请刷新后重新选择")?
            .clone();
        ensure!(
            std::path::Path::new(field(&project, "path")?).is_dir(),
            "项目目录不可用"
        );
        project["offset"] = json!(offset);
        project["sessions"] = json!([]);
        projects.push(project);
    }
    Ok(projects)
}
fn registration_folders(v: &V, projects: &mut [V]) -> Result<Vec<V>> {
    let rights = rows(&v["management"]);
    ensure!(rights.is_empty() || v["toolId"] == "codex", "UNSUPPORTED");
    ensure!(
        rights.iter().all(|k| matches!(
            k.as_str(),
            Some(
                "project.register"
                    | "project.update"
                    | "project.unshare"
                    | "session.hide"
                    | "session.rename"
                    | "session.archive"
                    | "session.restore"
            )
        )),
        "UNSUPPORTED"
    );
    ensure!(
        !rights
            .iter()
            .any(|k| k.as_str().is_some_and(|s| s.starts_with("session.")))
            || rows(&v["actions"]).iter().any(|k| k == "titles"),
        "管理会话须授权标题"
    );
    let paths: Vec<_> = rows(&v["registrationPaths"])
        .iter()
        .filter(|v| v.as_str().is_none_or(|p| !p.trim().is_empty()))
        .collect();
    ensure!(
        paths.is_empty() || rights.iter().any(|k| k == "project.register"),
        "请先开启注册目录"
    );
    ensure!(
        !projects.is_empty() || !paths.is_empty(),
        "请选择项目或待注册目录"
    );
    ensure!(paths.len() <= 16, "目录过多");
    let mut seen = HashSet::new();
    if !rights.is_empty() {
        for p in projects {
            let root = snv_vibe::canonical_dir(field(p, "path")?)?;
            ensure!(seen.insert(root.clone()), "重复项目");
            p["canonical"] = json!(root);
        }
    }
    let mut folders = Vec::new();
    for path in paths {
        let value = path.as_str().context("目录无效")?.trim();
        let canonical =
            snv_vibe::canonical_dir(value).context("请选择现有绝对目录，不支持链接或根目录")?;
        ensure!(seen.insert(canonical.clone()), "重复目录");
        folders.push(json!({"seed":nonce(),"path":value,"canonical":canonical,"expiresAt":(now()+1800)*1000,"sessions":[]}));
    }
    Ok(folders)
}
#[cfg(test)]
#[test]
fn management_requires_explicit_local_folders_and_titles() {
    let root = std::env::temp_dir().canonicalize().unwrap();
    let mut v = json!({"toolId":"codex","registrationPaths":[root]});
    assert!(registration_folders(&v, &mut []).is_err());
    v["management"] = json!(["project.register"]);
    let granted = registration_folders(&v, &mut []).unwrap();
    assert_eq!(granted.len(), 1);
    assert!(granted[0]["expiresAt"].as_u64().unwrap() > now() * 1000);
    v["management"] = json!(["session.delete", "project.register"]);
    assert!(registration_folders(&v, &mut []).is_err());
    v["management"] = json!(["session.rename", "project.register"]);
    assert!(registration_folders(&v, &mut []).is_err());
    v["actions"] = json!(["titles"]);
    v["toolId"] = json!("antigravity");
    assert!(registration_folders(&v, &mut []).is_err());
}
pub(super) async fn scope(v: &V) -> Result<V> {
    let mut result = resource(v).await?;
    let mut seen = HashSet::from([field(v, "toolId")?.to_string()]);
    let mut extra = vec![];
    for entry in rows(&v["extra"]) {
        ensure!(seen.insert(field(entry, "toolId")?.to_string()), "重复工具");
        extra.push(resource(entry).await?);
    }
    result["extra"] = json!(extra);
    Ok(result)
}
async fn resource(v: &V) -> Result<V> {
    let me = auth()?.session["id"].clone();
    let mut data = v.clone();
    upgrade(&mut data);
    let v = &data;
    ensure!(
        CLIENT.lock().unwrap().snapshot["policy"]
            .as_u64()
            .unwrap_or(0)
            & VIBE_HOST as u64
            != 0,
        "请先允许提供 Vibe"
    );
    let tool = field(v, "toolId")?;
    ensure!(
        matches!(tool, "codex" | "claude" | "antigravity"),
        "UNSUPPORTED"
    );
    let actions = rows(&v["actions"]);
    ensure!(
        actions.iter().all(|a| matches!(
            a.as_str(),
            Some("titles" | "path" | "create" | "continue" | "history" | "approval")
        )),
        "UNSUPPORTED"
    );
    if tool == "antigravity" {
        ensure!(
            actions.iter().all(|a| a == "titles" || a == "path"),
            "ACP 仅提供只读目录"
        );
    }
    if tool == "claude" {
        ensure!(
            !actions.iter().any(|a| a == "history"),
            "Claude 不支持读取历史"
        );
    }
    let candidates = if tool == "claude" {
        ensure!(
            actions.iter().any(|a| a == "approval"),
            "Claude 需要每轮批准"
        );
        let cache = CLAUDE_LIST.lock().unwrap();
        let (who, items) = cache.as_ref().context("请先批准模型枚举")?;
        ensure!(who == &me, "AUTH_CHANGED");
        items.clone()
    } else {
        models(tool).await?
    };
    let selected: Vec<_> = candidates
        .into_iter()
        .filter(|m| rows(&v["models"]).iter().any(|x| x["id"] == m["id"]))
        .collect();
    ensure!(!selected.is_empty(), "请选择模型");
    let data = v.clone();
    let (projects, folders) = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut projects = snapshot(&data)?;
        let folders = registration_folders(&data, &mut projects)?;
        Ok((projects, folders))
    })
    .await??;
    Ok(
        json!({"deviceId":me,"projectWide":true,"name":match tool{"codex"=>"Codex","antigravity"=>"Antigravity",_=>"Claude Code"},"toolId":tool,"actions":actions,"models":selected,"projects":projects,"folders":folders,"management":rows(&v["management"]),"registrationPaths":rows(&v["registrationPaths"]),"issuedAt":now()*1000}),
    )
}

pub(super) struct Link {
    peer: String,
    grant: String,
    revision: V,
    route: String,
    since: u64,
    ch: Arc<Channel>,
}
fn permitted(c: &Client, l: &Link) -> bool {
    let s = &c.snapshot;
    let owner = rows(&s["ownerLinks"])
        .iter()
        .any(|r| r["credential"] == l.grant);
    let policy = s[if owner { "ownerPolicy" } else { "policy" }]
        .as_u64()
        .unwrap_or(0) as u32;
    if s["enabled"] != true || c.offline {
        return false;
    }
    if l.ch.outgoing {
        policy & VIBE_USE != 0
            && rows(&s["vibePairs"]).iter().any(|p| {
                p["device"] == l.peer && p["credential"] == l.grant && p["revision"] == l.revision
            })
    } else {
        policy & VIBE_HOST != 0
            && rows(&s["vibeInbound"]).iter().any(|v| {
                v["device"] == l.peer && v["credential"] == l.grant && v["revision"] == l.revision
            })
    }
}
pub(super) fn attach(t: Ticket, ch: Channel, generation: u64) -> Result<V> {
    let mut c = CLIENT.lock().unwrap();
    ensure!(c.generation == generation, "AUTH_CHANGED");
    let out = ch.outgoing;
    let peer = if out {
        t.request.target.clone()
    } else {
        t.src.clone()
    };
    let ch = Arc::new(ch);
    let grant = t.request.credential.clone();
    let revision = rows(&c.snapshot[if out { "vibePairs" } else { "vibeInbound" }])
        .iter()
        .find(|r| r["device"] == peer && r["credential"] == grant)
        .context("AUTH_CHANGED")?["revision"]
        .clone();
    let link = Link {
        revision,
        peer: peer.clone(),
        grant: grant.clone(),
        route: t.request.route.clone(),
        since: now(),
        ch: ch.clone(),
    };
    ensure!(permitted(&c, &link), "PERMISSION_DENIED");
    let a = c.auth.clone().context("LOGIN_REQUIRED")?;
    if !out {
        access::local(&a, &t)?;
        c.inbound.insert(t.id.clone(), grant.clone());
    } else {
        for l in c.vibe.values().filter(|l| l.ch.outgoing && l.peer == peer) {
            l.ch.conn.close(0u32.into(), b"renew");
        }
    }
    let id = t.id.clone();
    c.vibe.insert(id.clone(), link);
    let sid = id.clone();
    let job = tokio::spawn(async move {
        if out {
            ch.conn.closed().await;
        } else {
            let _ = vibe::serve(&ch, move |q| {
                let id = t.id.clone();
                async move {
                    let ctx = (|| -> Result<_> {
                        let c = CLIENT.lock().unwrap();
                        let l = c.vibe.get(&id).context("AUTH_CHANGED")?;
                        ensure!(permitted(&c, l));
                        let a = c.auth.as_ref().context("LOGIN_REQUIRED")?;
                        let own = rows(&c.snapshot["ownerLinks"])
                            .iter()
                            .any(|r| r["credential"] == l.grant && r["src"] == l.peer);
                        let scope = if own {
                            V::Null
                        } else {
                            ensure!(c.snapshot["pairVersion"] == 3, "UPGRADE_REQUIRED");
                            let g = access::records(a, "")?
                                .into_iter()
                                .find(|g| g["id"] == l.grant && access::permits(g, "vibe", None))
                                .context("AUTH_CHANGED")?;
                            g["vibe"].clone()
                        };
                        Ok((
                            provider()?,
                            scope,
                            l.peer.clone(),
                            l.grant.clone(),
                            a.session["id"].clone(),
                            own,
                        ))
                    })();
                    if let Ok((h, mut scope, peer, grant, me, own)) = ctx {
                        if own {
                            scope = owner_scope(&grant, &me).await;
                        }
                        let request = q.clone();
                        let Ok(Ok(scope)) =
                            tokio::task::spawn_blocking(move || expand(scope, &peer, &request))
                                .await
                        else {
                            return json!({"error":"RESOURCE_UNAVAILABLE"});
                        };
                        if !CLIENT
                            .lock()
                            .unwrap()
                            .vibe
                            .get(&id)
                            .is_some_and(|l| l.ch.conn.close_reason().is_none())
                        {
                            return json!({"error":"AUTH_CHANGED"});
                        }
                        let result = h.wire(&scope, &q).await;
                        if CLIENT.lock().unwrap().vibe.contains_key(&id) {
                            return result;
                        }
                    }
                    json!({"error":"AUTH_CHANGED"})
                }
            })
            .await;
        }
        {
            let mut c = CLIENT.lock().unwrap();
            c.vibe.remove(&sid);
            c.active.remove(&sid);
            c.inbound.remove(&sid);
        }
        let _ = a.call("stop", &json!({"id":sid})).await;
    });
    c.active.insert(id.clone(), job.abort_handle());
    Ok(json!({"id":id}))
}
pub(super) fn maintain(a: &Auth) {
    let mut c = CLIENT.lock().unwrap();
    let s = c.snapshot.clone();
    if s["enabled"] != true
        || s["ownerPolicy"]
            .as_u64()
            .or_else(|| s["policy"].as_u64())
            .unwrap_or(0)
            & VIBE_HOST as u64
            == 0
    {
        shutdown();
    }
    for (id, l) in &c.vibe {
        if !l.ch.outgoing
            && !permitted(&c, l)
            && let Some(host) = HOST.lock().unwrap().as_ref()
        {
            let _ = host.disconnect(&l.grant, &l.peer);
        }
        if !permitted(&c, l) || (now() > l.since + 6 && !rows(&s["active"]).iter().any(|v| v == id))
        {
            l.ch.conn.close(0u32.into(), b"auth");
        }
    }
    if s["enabled"] != true {
        return;
    }
    for row in rows(&s["vibePairs"]) {
        if s[if row["owner"] == true {
            "ownerPolicy"
        } else {
            "policy"
        }]
        .as_u64()
        .unwrap_or(0)
            & VIBE_USE as u64
            == 0
        {
            continue;
        }
        let Some(peer) = row["device"].as_str() else {
            continue;
        };
        let key = format!("vibe-{peer}");
        let since = c
            .vibe
            .values()
            .filter(|l| {
                l.ch.outgoing
                    && l.peer == peer
                    && row["credential"] == l.grant
                    && l.ch.conn.close_reason().is_none()
            })
            .map(|l| l.since)
            .max();
        let Some(seen) = rows(&s["devices"])
            .iter()
            .find(|d| d["id"] == peer)
            .and_then(|d| d["last_seen"].as_u64())
        else {
            continue;
        };
        if !vibe::needs_connection(
            now(),
            seen,
            c.retry.get(&key).copied().unwrap_or_default(),
            since,
        ) {
            continue;
        }
        c.retry.insert(key, now() + 30);
        let a = a.clone();
        let peer = peer.to_owned();
        let expected = row["credential"].clone();
        tokio::spawn(async move {
            if let Ok((id, pwd)) = access::peer(&a, &peer, "vibe", None)
                && expected == id
            {
                let line = saved(&format!("vibe-relay-{id}")).ok().flatten().is_some();
                let r = json!({"target":peer,"kind":"vibe","route":if line{"relay"}else{"direct"},"confirm":line,"credential":id});
                if let Ok(req) = serde_json::from_value(r) {
                    let _ = launch(a, req, pwd, true).await;
                }
            }
        });
    }
}
pub(super) fn forget(id: &str) -> Result<()> {
    let c = CLIENT.lock().unwrap();
    for l in c.vibe.values().filter(|l| l.ch.outgoing && l.grant == id) {
        l.ch.conn.close(0u32.into(), b"forget");
    }
    erase(&format!("vibe-relay-{id}"))
}
pub(super) fn route(args: &V) -> Result<V> {
    let id = field(args, "grantId")?;
    let relay = match field(args, "route")? {
        "relay" => true,
        "direct" => false,
        _ => bail!("INVALID_ARGUMENT"),
    };
    let mut c = CLIENT.lock().unwrap();
    let pair = rows(&c.snapshot["vibePairs"])
        .iter()
        .find(|p| p["credential"] == id)
        .context("AUTH_CHANGED")?;
    let peer = field(pair, "device")?.to_owned();
    let key = format!("vibe-relay-{id}");
    if relay {
        ensure!(
            args["confirm"] == true && c.snapshot["membership"]["plan"] == "relay",
            "请确认中继流量及会员资格"
        );
        store(&key, "1")?;
    } else {
        erase(&key)?;
    }
    for link in c.vibe.values().filter(|l| l.ch.outgoing && l.grant == id) {
        link.ch.conn.close(0u32.into(), b"route");
    }
    c.retry.remove(&format!("vibe-{peer}"));
    Ok(json!({}))
}
pub(super) async fn request(op: &str, args: &V) -> Result<V> {
    let session = local_vibe_session()?;
    let links = {
        let c = CLIENT.lock().unwrap();
        if c.snapshot["ownerPolicy"]
            .as_u64()
            .or_else(|| c.snapshot["policy"].as_u64())
            .unwrap_or(0)
            & VIBE_USE as u64
            == 0
        {
            ensure!(op == "catalog", "AUTH_CHANGED");
            return Ok(json!({"devices":[]}));
        }
        let a = c.auth.as_ref().context("LOGIN_REQUIRED")?;
        let mut links = Vec::new();
        for pair in rows(&c.snapshot["vibePairs"]) {
            let peer = field(pair, "device")?;
            let grant = field(pair, "credential")?;
            let Some(device) = rows(&c.snapshot["devices"])
                .iter()
                .find(|d| d["id"] == peer)
            else {
                continue;
            };
            if pair["owner"] != true
                && !access::records(a, peer)?.iter().any(|g| {
                    g["id"] == grant
                        && g["recipient"] == a.session["id"]
                        && access::permits(g, "vibe", None)
                })
            {
                continue;
            }
            let link = c.vibe.values().find(|l| {
                l.ch.outgoing
                    && l.peer == peer
                    && l.grant == grant
                    && permitted(&c, l)
                    && l.ch.conn.close_reason().is_none()
            });
            let route = if let Some(l) = link {
                &l.route
            } else if saved(&format!("vibe-relay-{grant}"))?.is_some() {
                "relay"
            } else {
                "direct"
            };
            let revision = pair["revision"].as_str().unwrap_or(grant);
            let desc = json!({"deviceId":peer,"grantId":grant,"revision":revision,"name":device["name"],"route":route,"online":false,"tools":[],"actions":[]});
            links.push((desc, link.map(|l| l.ch.clone())));
        }
        links
    };
    let mut jobs = tokio::task::JoinSet::new();
    for (mut d, link) in links {
        if op != "catalog"
            && (args["deviceId"] != d["deviceId"]
                || args["grantId"] != d["grantId"]
                || args["revision"] != d["revision"])
        {
            continue;
        }
        let mut q = json!({"op":op,"args":args});
        // Happy uses the device-specific pairing revision. The native V1 host
        // still keys the shared resource store by credential.
        if op != "catalog" {
            q["args"]["revision"] = d["grantId"].clone();
        }
        let catalog = op == "catalog";
        jobs.spawn(async move {
            if let Some(ch) = link {
                let result = vibe::call(&ch, &q).await;
                if let Ok(reply) = result
                    && ch.conn.close_reason().is_none()
                {
                    {
                        let c = CLIENT.lock().unwrap();
                        ensure!(
                            c.vibe
                                .values()
                                .any(|l| Arc::ptr_eq(&l.ch, &ch) && permitted(&c, l)),
                            "AUTH_CHANGED"
                        );
                    }
                    if let Some(code) = reply["error"].as_str() {
                        ensure!(
                            matches!(
                                code,
                                "AUTH_CHANGED"
                                    | "PERMISSION_DENIED"
                                    | "SESSION_BUSY"
                                    | "UNSUPPORTED"
                                    | "INVALID_ARGUMENT"
                                    | "IDEMPOTENCY_CONFLICT"
                                    | "OUTCOME_UNKNOWN"
                                    | "VERSION_CONFLICT"
                                    | "FOLDER_EXPIRED"
                                    | "ALREADY_EXISTS"
                                    | "RESPONSE_TOO_LARGE"
                            ),
                            "REQUEST_FAILED"
                        );
                        bail!("{}", code)
                    }
                    let v = &reply["data"];
                    if !catalog {
                        return Ok(v.clone());
                    }
                    if v["grantId"] == d["grantId"]
                        && v["deviceId"] == d["deviceId"]
                        && v["actions"].is_array()
                        && v["tools"].as_array().is_some_and(|tools| {
                            tools.iter().all(|t| {
                                t["id"].is_string()
                                    && t["models"].as_array().is_some_and(|models| {
                                        models.iter().all(|m| {
                                            m["id"].is_string()
                                                && m["name"].is_string()
                                                && m["capabilities"].is_array()
                                        })
                                    })
                            })
                        })
                    {
                        d["online"] = json!(true);
                        d["tools"] = v["tools"].clone();
                        d["actions"] = v["actions"].clone();
                    }
                }
            }
            ensure!(catalog, "DEVICE_UNAVAILABLE");
            Ok::<_, anyhow::Error>(d)
        });
    }
    let mut devices = vec![];
    while let Some(r) = jobs.join_next().await {
        ensure!(local_vibe_session()? == session, "AUTH_CHANGED");
        if op != "catalog" {
            return r?;
        }
        if let Ok(Ok(d)) = r {
            devices.push(d)
        }
    }
    ensure!(op == "catalog", "AUTH_CHANGED");
    devices.sort_by_key(|v| v["deviceId"].as_str().unwrap_or_default().to_owned());
    Ok(json!({"devices":devices}))
}

fn upgrade(r: &mut V) {
    r["projectWide"] = json!(true);
    r["management"] = json!([]);
    r["registrationPaths"] = json!([]);
    r["folders"] = json!([]);
    r["actions"] = match r["toolId"].as_str() {
        Some("codex") => {
            r["management"] = json!([
                "project.update",
                "project.unshare",
                "session.hide",
                "session.rename",
                "session.archive",
                "session.restore"
            ]);
            json!(["titles", "path", "create", "continue", "history"])
        }
        Some("claude") => json!(["titles", "path", "create", "continue", "approval"]),
        _ => json!(["titles", "path"]),
    };
}
fn all_pages(tool: &str, key: Option<&str>) -> Result<Vec<V>> {
    let mut items = vec![];
    loop {
        let page = vibe_history::read_scope(
            &json!({"tool":tool,"project":key,"offset":items.len()}),
            true,
        )?;
        let batch = rows(&page["items"]);
        items.extend_from_slice(batch);
        if page["more"] != true {
            return Ok(items);
        }
        ensure!(batch.len() == 5, "INCOMPLETE_INDEX");
    }
}
async fn owner_scope(grant: &str, me: &V) -> V {
    static CACHE: tokio::sync::Mutex<Option<(u64, V, V)>> = tokio::sync::Mutex::const_new(None);
    let mut cache = CACHE.lock().await;
    if let Some((stamp, id, data)) = &*cache
        && id == me
        && *stamp + 30 > now()
    {
        let mut result = data.clone();
        result["id"] = json!(grant);
        return result;
    }
    let mut parts = vec![];
    for (tool, name) in [
        ("codex", "Codex"),
        ("claude", "Claude Code"),
        ("antigravity", "Antigravity"),
    ] {
        let projects = tokio::task::spawn_blocking(move || all_pages(tool, None))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let models = if tool == "claude" {
            CLAUDE_LIST
                .lock()
                .unwrap()
                .as_ref()
                .filter(|(id, _)| id == me)
                .map(|(_, m)| m.clone())
                .unwrap_or_default()
        } else {
            models(tool).await.unwrap_or_default()
        };
        if !projects.is_empty() || !models.is_empty() {
            parts.push(json!({"toolId":tool,"name":name,"projects":projects,"models":models}));
        }
    }
    let mut result = if parts.is_empty() {
        json!({})
    } else {
        parts.remove(0)
    };
    result["id"] = json!(grant);
    result["deviceId"] = me.clone();
    result["extra"] = json!(parts);
    *cache = Some((now(), me.clone(), result.clone()));
    result
}
fn expand(mut scope: V, peer: &str, q: &V) -> Result<V> {
    let grant = field(&scope, "id")?.to_owned();
    let mut extra = scope["extra"]
        .take()
        .as_array()
        .cloned()
        .unwrap_or_default();
    for r in std::iter::once(&mut scope).chain(extra.iter_mut()) {
        upgrade(r);
        r["recipient"] = json!(peer);
        let tool = field(r, "toolId")?.to_owned();
        if let Some(projects) = r["projects"].as_array_mut() {
            for p in projects {
                let path = field(p, "path")?.to_owned();
                if q["args"]["projectId"] != snv_vibe::project_id(&grant, &tool, &path) {
                    continue;
                }
                if tool == "codex" {
                    let root = snv_vibe::canonical_dir(&path)?;
                    ensure!(
                        p["canonical"].is_null() || p["canonical"] == json!(root),
                        "AUTH_CHANGED"
                    );
                    p["canonical"] = json!(root);
                }
                let key = field(p, "key")?;
                p["sessions"] = json!(all_pages(&tool, Some(key))?);
            }
        }
    }
    scope["extra"] = json!(extra);
    Ok(scope)
}
