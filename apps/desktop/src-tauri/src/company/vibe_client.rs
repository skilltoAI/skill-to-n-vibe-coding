use super::*;
use snv_vibe::Host;
pub(super) static CLAUDE_LIST: Mutex<Option<(V, Vec<V>)>> = Mutex::new(None);
static HOST: Mutex<Option<Arc<Host>>> = Mutex::new(None);
pub(super) fn claude_adapter() -> Result<snv_vibe::claude::Adapter> {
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
pub(super) fn provider() -> Result<Arc<Host>> {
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
    READERS.lock().unwrap().clear();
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
                        let refresh=q["op"]=="catalog" && matches!(q["args"]["refresh"].as_str(),Some("initial"|"manual"));
                        let source=if own {json!("owner")} else {json!(hash(&scope.to_string()))};
                        if refresh {
                            if own {
                                let Ok(snapshot)=owner_scope(&grant,&me).await else{return json!({"error":"INCOMPLETE_INDEX"})};
                                scope=snapshot;
                                #[cfg(target_os="macos")]
                                if let Some(entry)=approved_workspace(&me,&peer){apply_workspace(&mut scope,entry);}
                            }
                            scope["id"]=json!(grant);
                            scope["deviceId"]=me.clone();
                            scope["policySource"]=source.clone();
                            let who=peer.clone();
                            let key=grant.clone();
                            let host=h.clone();
                            let expanded=tokio::task::spawn_blocking(move||{
                                let s=expand(scope,&who,own)?;
                                host.install_directory(&key,&who,s)
                            }).await;
                            scope=match expanded{
                                Ok(Ok(v))=>v,
                                Ok(Err(e)) if e.to_string()=="UPGRADE_REQUIRED"=>return json!({"error":"UPGRADE_REQUIRED"}),
                                _=>return json!({"error":"INCOMPLETE_INDEX"})
                            };
                        }else{
                            scope=match h.directory(&grant,&peer){
                                Ok(v)=>v,
                                Err(_)=>return json!({"error":"CATALOG_REQUIRED","acceptance":"rejected"})
                            };
                        }
                        if scope["policySource"]!=source || scope["deviceId"]!=me {return json!({"error":"AUTH_CHANGED"})}
                        if q["args"]["catalogRevision"].is_string() && q["args"]["catalogRevision"]!=scope["catalogRevision"] {return json!({"error":"VERSION_CONFLICT"})}
                        #[cfg(any(windows,target_os="macos"))]
                        if own && let Some(policy)=private_registration("owner-models.json"){
                            apply_owner_models(&mut scope,&me,&peer,&policy);
                        }
                        // Clear any credential-supplied field before attaching a private owner permit.
                        if let Some(map)=scope.as_object_mut(){
                            map.remove("ownerPreapproval");
                            map.remove("ownerTextPolicy");
                        }
                        #[cfg(any(windows,target_os="macos"))]
                        if own && matches!(q["op"].as_str(),Some("catalog"|"create"|"create_effort"|"create_agent"|"create_skill"))
                            && let Some(policy)=private_registration("owner-text.json")
                            && policy["provider"]==me && policy["receiver"]==peer
                            && policy["grant"]==grant && policy["scope"]=="claude-text" {
                            scope["ownerTextPolicy"]=policy;
                        }
                        #[cfg(target_os="macos")]
                        if own && q["op"]=="create" && q["args"]["toolId"]=="claude"
                          && let Some(permit)=private_registration("owner-approval.json")
                          && permit["provider"]==me && permit["receiver"]==peer
                          && permit["toolId"]=="claude" && permit["scope"]=="exact-two-turns" {
                            scope["ownerPreapproval"]=permit;
                        }
                        if !CLIENT
                            .lock()
                            .unwrap()
                            .vibe
                            .get(&id)
                            .is_some_and(|l| l.ch.conn.close_reason().is_none())
                        {
                            return json!({"error":"AUTH_CHANGED"});
                        }
                        let mut q=q;
                        match q["op"].as_str(){
                            Some("create_effort"|"create_skill"|"create_agent")=>q["op"]=json!("create"),
                            Some("dispatch_effort"|"dispatch_skill"|"dispatch_agent")=>q["op"]=json!("dispatch"),
                            _=>{}
                        }
                        scope["allowNativeSkills"]=json!(true);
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
    READERS.lock().unwrap().retain(|_,(_,at,_)|now().saturating_sub(*at)<10);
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
// A single encrypted response stream per subscription, not a new RPC per page.
// Dropping a cancelled/abandoned reader also stops the corresponding sender.
type ReaderKey=(usize,String,String,String);
type Readers=HashMap<ReaderKey,(u64,u64,vibe::Subscription)>;
static READERS:std::sync::LazyLock<Mutex<Readers>>=std::sync::LazyLock::new(Default::default);
async fn read_stream(ch:&Arc<Channel>,q:&V)->Result<V>{
 let a=&q["args"];
 let key=(ch.conn.stable_id(),field(a,"grantId")?.into(),field(a,"taskId")?.into(),field(a,"subscriptionId")?.into());
 let after=a["afterSeq"].as_u64().context("INVALID_ARGUMENT")?;
 let cached=READERS.lock().unwrap().remove(&key);
 let mut stream=match cached{
    Some((expected,_,stream)) if expected==after=>stream,
    _=>vibe::Subscription::open(ch,q).await?
 };
 let reply=stream.next().await?;
 let p=&reply["data"];
 if reply["error"].is_null() && p["items"].is_array() && (p["more"]==true || !matches!(p["state"].as_str(),Some("completed"|"failed"|"unknown"|"cancelled"))){
    let next=rows(&p["items"]).last().and_then(|e|e["seq"].as_u64()).unwrap_or(after);
    let mut readers=READERS.lock().unwrap();
    ensure!(readers.len()<16,"SESSION_BUSY");
    readers.insert(key,(next,now(),stream));
 }
 Ok(reply)
}
pub(super) async fn request(op: &str, args: &V) -> Result<V> {
    let session = local_vibe_session()?;
    let targeted=args["deviceId"].is_string();
    if op=="catalog" && !args["refresh"].is_null(){ensure!(targeted && matches!(args["refresh"].as_str(),Some("initial"|"manual")),"INVALID_ARGUMENT");}
    let links = {
        let c = CLIENT.lock().unwrap();
        if op=="presence" {
            ensure!(!c.offline && c.snapshot["enabled"]==true && c.snapshot["vibePairs"].is_array(),"DEVICE_UNAVAILABLE");
        }
        if c.snapshot["ownerPolicy"]
            .as_u64()
            .or_else(|| c.snapshot["policy"].as_u64())
            .unwrap_or(0)
            & VIBE_USE as u64
            == 0
        {
            ensure!(matches!(op,"catalog"|"presence"), "AUTH_CHANGED");
            return Ok(json!({"devices":[]}));
        }
        let a = c.auth.as_ref().context("LOGIN_REQUIRED")?;
        let mut links = Vec::new();
        for pair in rows(&c.snapshot["vibePairs"]) {
            let peer = field(pair, "device")?;
            let grant = field(pair, "credential")?;
            // Don't consult unrelated offline devices or their vaults on the task path.
            if (targeted || !matches!(op,"catalog"|"presence"))&&(args["deviceId"]!=peer||args["grantId"]!=grant){continue;}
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
            } else if op=="presence" {"offline"} else if saved(&format!("vibe-relay-{grant}"))?.is_some() {
                "relay"
            } else {
                "direct"
            };
            let revision = pair["revision"].as_str().unwrap_or(grant);
            let desc = json!({"deviceId":peer,"grantId":grant,"revision":revision,"name":device["name"],"route":route,"online":false,"tools":[],"actions":[]});
            links.push((desc, link.map(|l| l.ch.clone())));
        }
        if op=="presence" {
            let devices=links.into_iter().map(|(mut d,ch)|{d["online"]=json!(ch.is_some());d}).collect::<Vec<_>>();
            return Ok(json!({"devices":devices}));
        }
        links
    };
    let mut jobs = tokio::task::JoinSet::new();
    for (mut d, link) in links {
        if (targeted||op != "catalog")
            && (args["deviceId"] != d["deviceId"]
                || args["grantId"] != d["grantId"]
                || args["revision"] != d["revision"])
        {
            continue;
        }
        // Old providers reject these operation names before submitting a turn.
        let wire_op=match (op,args.get("reasoningEffort").is_some()){
            ("create",_) if ["executionMode","skillName","toolName"].iter().any(|k|args.get(*k).is_some())=>"create_agent",
            ("dispatch",_) if ["executionMode","skillName","toolName"].iter().any(|k|args.get(*k).is_some())=>"dispatch_agent",
            ("create",true)=>"create_effort",("dispatch",true)=>"dispatch_effort",_=>op
        };
        let mut q = json!({"op":wire_op,"args":args});
        // Happy uses the device-specific pairing revision. The native V1 host
        // still keys the shared resource store by credential.
        if op != "catalog" {
            q["args"]["revision"] = d["grantId"].clone();
        }
        let catalog = op == "catalog";
        jobs.spawn(async move {
            if let Some(ch) = link {
                let result = if q["op"]=="subscribe" && q["args"]["eventStream"]==true{
                    tokio::time::timeout(Duration::from_secs(15),read_stream(&ch,&q)).await.context("OUTCOME_UNKNOWN")?
                }else{vibe::call(&ch,&q).await};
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
                        if matches!(q["op"].as_str(),Some("create"|"dispatch"|"create_effort"|"dispatch_effort"|"create_skill"|"dispatch_skill"|"create_agent"|"dispatch_agent")) && reply["acceptance"]=="rejected" && matches!(code,"OWNER_AUTO_REQUIRED"|"INVALID_ARGUMENT"|"VERSION_CONFLICT"|"SESSION_BUSY"|"SESSION_CONFLICT"|"SELF_DISPATCH"|"UNSUPPORTED"|"UPGRADE_REQUIRED"|"IDEMPOTENCY_CONFLICT"|"PERMISSION_DENIED"|"CATALOG_REQUIRED"){
                            bail!("REJECTED_{code}");
                        }
                        ensure!(
                            matches!(
                                code,
                                "AUTH_CHANGED"
                                    | "OWNER_AUTO_REQUIRED" | "CATALOG_REQUIRED" | "INCOMPLETE_INDEX"
                                    | "PERMISSION_DENIED"
                                    | "SESSION_BUSY" | "SESSION_CONFLICT" | "SELF_DISPATCH" | "DECISION_STALE" | "UPGRADE_REQUIRED" | "NOT_FOUND"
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
                        if targeted {ensure!(v["catalogRevision"].is_string(),"UPGRADE_REQUIRED");}
                        d["catalogRevision"]=v["catalogRevision"].clone();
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
        if targeted {let d=r??;ensure!(d["online"]==true,"DEVICE_UNAVAILABLE");devices.push(d);continue;}
        if let Ok(Ok(d)) = r {
            devices.push(d)
        }
    }
    ensure!(op == "catalog", "AUTH_CHANGED");
    ensure!(!targeted||devices.len()==1,"AUTH_CHANGED");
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
    let page=vibe_history::sync_index(&json!({"tool":tool,"project":key,"offset":0}))?;
    ensure!(page["more"]!=true,"INCOMPLETE_INDEX");
    Ok(rows(&page["items"]).to_vec())
}
async fn owner_scope(grant: &str, me: &V) -> Result<V> {
    let mut parts = vec![];
    for (tool, name) in [
        ("codex", "Codex"),
        ("claude", "Claude Code"),
        ("antigravity", "Antigravity"),
    ] {
        let projects = tokio::task::spawn_blocking(move || all_pages(tool, None)).await??;
        let mut discovery_error: Option<&str> = None;
        let models = if tool == "claude" {
            CLAUDE_LIST
                .lock()
                .unwrap()
                .as_ref()
                .filter(|(id, _)| id == me)
                .map(|(_, m)| m.clone())
                .unwrap_or_default()
        } else {
            match models(tool).await {
                Ok(items) => items,
                Err(e) => {
                    discovery_error = Some(match (tool, e.to_string().as_str()) {
                        (_, "UNSUPPORTED") => "RUNTIME_UNAVAILABLE",
                        ("codex", _) => "CODEX_MODEL_LIST_FAILED",
                        _ => "MODEL_DISCOVERY_FAILED",
                    });
                    vec![]
                }
            }
        };
        if !projects.is_empty() || !models.is_empty() {
            parts.push(json!({"toolId":tool,"name":name,"projects":projects,"models":models,"modelDiscoveryError":discovery_error}));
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
    Ok(result)
}
fn expand(mut scope: V, peer: &str, own:bool) -> Result<V> {
    let mut extra = scope["extra"]
        .take()
        .as_array()
        .cloned()
        .unwrap_or_default();
    for r in std::iter::once(&mut scope).chain(extra.iter_mut()) {
        if own {upgrade(r);} else { ensure!(r["projectWide"]==true,"UPGRADE_REQUIRED"); }
        if r["toolId"].is_null(){continue;}
        r["recipient"] = json!(peer);
        let tool = field(r, "toolId")?.to_owned();
        if let Some(projects) = r["projects"].as_array_mut() {
            for p in projects {
                let path = field(p, "path")?.to_owned();
                if tool=="codex" && let Ok(root)=snv_vibe::canonical_dir(&path){
                    ensure!(p["canonical"].is_null() || p["canonical"]==json!(root),"AUTH_CHANGED");
                    p["canonical"]=json!(root);
                }
                if tool=="claude" && !own {
                    // The saved project selection never supplies a session list.
                    p["sessions"]=json!(all_pages(&tool,Some(field(p,"key")?))?);
                } else if tool!="claude" && let Some(key)=p["key"].as_str(){
                    p["sessions"]=json!(all_pages(&tool,Some(key))?);
                }
            }
        }
    }
    scope["extra"] = json!(extra);
    Ok(scope)
}

#[cfg(any(windows,target_os = "macos"))]
pub(super) fn persist_models(c: &Client, me: &V, models: &[V]) -> Result<()> {
    let Some(mut policy) = private_registration("owner-models.json") else { return Ok(()) };
    if policy["provider"] != *me || policy["scope"]!="owner-native-projects" || policy["toolId"]!="claude" {
        return Ok(())
    }
    let peer=&policy["receiver"];
    ensure!(peer.as_str().is_some_and(|s|!s.is_empty()) &&
        !c.offline && c.snapshot["enabled"]==true &&
        c.snapshot["ownerPolicy"].as_u64().unwrap_or(0) & VIBE_HOST as u64 != 0 &&
        rows(&c.snapshot["ownerLinks"]).iter().any(|l| l["src"]==*peer &&
            l["credential"].is_string() && rows(&c.snapshot["vibeInbound"]).iter()
              .any(|v|v["device"]==*peer && v["credential"]==l["credential"])), "AUTH_CHANGED");
    let file=config::path().context("config")?.with_file_name("vibe-claude").join("owner-models.json");
    replace_models(&file,&mut policy,models)
}

#[cfg(windows)]
fn read_policy(file: &std::path::Path, name: &str) -> Option<V> {
    use std::os::windows::fs::MetadataExt;
    let meta = file.symlink_metadata().ok()?;
    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 || meta.len() > 70000 { return None; }
    let raw = config::secret::vibe_policy(&std::fs::read(file).ok()?, name, false).ok()?;
    if raw.len() > if name == "owner-models.json" {65536} else {4096} {return None}
    serde_json::from_slice(&raw).ok()
}

#[cfg(windows)]
fn private_registration(name: &str) -> Option<V> {
    let file = config::path()?.with_file_name("vibe-claude").join(name);
    claude_adapter().ok()?;
    read_policy(&file, name)
}

#[cfg(any(windows,target_os = "macos"))]
fn replace_models(file:&std::path::Path,policy:&mut V,models:&[V])->Result<()> {
    #[cfg(target_os="macos")]
    use std::os::unix::fs::OpenOptionsExt;
    use std::io::Write;
    let mut ids=std::collections::HashSet::new();
    ensure!(models.iter().all(|m|m["id"].as_str().is_some_and(|id|ids.insert(id)) &&
        m.get("requiresApproval").is_none()),"INVALID_MODELS");
    let previous=policy.clone();
    policy["models"]=json!(models);
    let mut check=json!({"toolId":"claude","models":[]});
    apply_owner_models(&mut check,&policy["provider"],policy["receiver"].as_str().context("AUTH_CHANGED")?,policy);
    ensure!(rows(&check["models"]).len()==models.len(),"INVALID_MODELS");
    let bytes=serde_json::to_vec(policy)?;
    ensure!(bytes.len()<=65536,"INVALID_MODELS");
    let tmp=file.with_extension(format!("{}.tmp",rand::random::<u128>()));
    #[cfg(windows)]
    let bytes=config::secret::vibe_policy(&bytes,"owner-models.json",true)?;
    let mut options=std::fs::OpenOptions::new();
    #[cfg(target_os="macos")]
    options.mode(0o600);
    let mut out=options.write(true).create_new(true).open(&tmp)?;
    let result=(||->Result<()>{
        out.write_all(&bytes)?;
        out.sync_all()?;
        drop(out);
        #[cfg(windows)]
        ensure!(read_policy(file,"owner-models.json").as_ref()==Some(&previous),"AUTH_CHANGED");
        #[cfg(target_os="macos")]
        ensure!(serde_json::from_slice::<V>(&std::fs::read(file)?)?==previous,"AUTH_CHANGED");
        std::fs::rename(&tmp,file)?;
        Ok(())
    })();
    if result.is_err(){let _=std::fs::remove_file(tmp);}
    result
}

#[cfg(all(test,any(windows,target_os="macos")))]
#[test]
fn owner_models_replace_private_receipt(){
    #[cfg(target_os="macos")]
    use std::os::unix::fs::MetadataExt;
    let dir=tempfile::tempdir().unwrap();
    let file=dir.path().join("owner-models.json");
    let mut policy=json!({"toolId":"claude","scope":"owner-native-projects","provider":"a","receiver":"b","models":[]});
    #[cfg(target_os="macos")]
    std::fs::write(&file,policy.to_string()).unwrap();
    #[cfg(windows)]
    {
        let data=policy.to_string();
        std::fs::write(&file,&data).unwrap();
        assert!(read_policy(&file,"owner-models.json").is_none());
        std::fs::write(&file,config::secret::vibe_policy(data.as_bytes(),"owner-models.json",true).unwrap()).unwrap();
        assert!(read_policy(&file,"owner-text.json").is_none());
    }
    let models:Vec<_>=["default","opus","fable","sonnet","haiku"].iter().map(|id|json!({"id":id,"mode":"agent","available":true,"capabilities":["text"],"evidence":"supportedModels"})).collect();
    replace_models(&file,&mut policy,&models).unwrap();
    #[cfg(windows)]
    assert_eq!(read_policy(&file,"owner-models.json").unwrap()["models"],json!(models));
    #[cfg(target_os="macos")]
    assert_eq!(file.metadata().unwrap().mode()&0o777,0o600);
    #[cfg(target_os="macos")]
    assert_eq!(serde_json::from_slice::<V>(&std::fs::read(&file).unwrap()).unwrap()["models"],json!(models));
    assert!(replace_models(&file,&mut policy.clone(),&[json!({"id":"fake"})]).is_err());
    assert!(replace_models(&file,&mut policy.clone(),&[models[0].clone(),models[0].clone()]).is_err());
    replace_models(&file,&mut policy,&models[1..2]).unwrap();
    assert_eq!(policy["models"],json!([models[1]]));
}

/// A locally provisioned, time-limited workspace is scoped to an existing
/// owner link. Never put a peer-specific entry into the shared directory cache.
#[cfg(target_os = "macos")]
fn private_registration(name: &str) -> Option<V> {
    use std::os::unix::fs::MetadataExt;
    let file = config::path()?.with_file_name("vibe-claude").join(name);
    let meta = file.symlink_metadata().ok()?;
    if !meta.is_file()
        || meta.len() > if name=="owner-models.json" {65536} else {4096}
        || meta.mode() & 0o077 != 0
        || meta.uid() != unsafe { libc::geteuid() }
    {
        return None;
    }
    let entry: V = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    claude_adapter().ok()?;
    Some(entry)
}

#[cfg(target_os = "macos")]
fn approved_workspace(me: &V, peer: &str) -> Option<V> {
    let entry = private_registration("approved-workspace.json")?;
    use std::os::unix::fs::MetadataExt;
    if !valid_workspace(&entry, me, peer, now()) {
        return None;
    }
    let path = snv_vibe::canonical_dir(entry["path"].as_str()?).ok()?;
    let dir = path.metadata().ok()?;
    if path.parent()? != std::path::Path::new("/private/tmp")
        || dir.uid() != unsafe { libc::geteuid() }
        || dir.mode() & 0o077 != 0
        || entry["dev"] != dir.dev()
        || entry["inode"] != dir.ino()
        || path.read_dir().ok()?.next().is_some()
    {
        return None;
    }
    Some(entry)
}

#[cfg(any(target_os = "macos", test))]
fn valid_workspace(v: &V, me: &V, peer: &str, t: u64) -> bool {
    v["provider"] == *me
        && v["receiver"] == peer
        && !peer.is_empty()
        && me.is_string()
        && v["approvedAt"]
            .as_u64()
            .is_some_and(|at| at <= t && t - at < 7200)
        && v["model"]["id"] == "haiku"
        && v["model"]["evidence"] == "supportedModels"
        && v["model"]["available"] == true
        && v["model"]["mode"] == "agent"
        && v["model"]["capabilities"] == json!(["text"])
}

#[cfg(any(target_os = "macos", test))]
fn apply_workspace(scope: &mut V, entry: V) {
    let path = &entry["path"];
    let Some(grant) = scope["id"].as_str() else {
        return;
    };
    let pid = snv_vibe::project_id(grant, "claude", path.as_str().unwrap_or_default());
    let stamp = entry["approvedAt"].as_u64().unwrap_or_default();
    let mut model = entry["model"].clone();
    model["temporary"] = json!(true);
    model["projectIds"] = json!([pid]);
    model["expiresAt"] = json!((stamp + 7200) * 1000);
    let project = json!({"path":path,"key":path,"updatedAt":stamp*1000,"temporary":true});
    let target = if scope["toolId"] == "claude" {
        scope
    } else {
        let Some(extra) = scope["extra"].as_array_mut() else {
            return;
        };
        let index = extra
            .iter()
            .position(|c| c["toolId"] == "claude")
            .unwrap_or_else(|| {
                extra.push(
                    json!({"toolId":"claude","name":"Claude Code","projects":[],"models":[]}),
                );
                extra.len() - 1
            });
        &mut extra[index]
    };
    // Keep the original owner directory intact. The temporary model carries an
    // opaque project restriction, checked by the provider even for older clients.
    if let Some(items) = target["projects"].as_array_mut() {
        if let Some(p) = items.iter_mut().find(|p| p["path"] == *path) {
            p["temporary"] = json!(true)
        } else {
            items.push(project)
        }
    }
    if let Some(models) = target["models"].as_array_mut()
        && !models.iter().any(|m| m["id"] == model["id"])
    {
        models.push(model)
    }
}

// Imported only by the authenticated owner branch, after cloning the common
// project index. Never merge the receipt into the passcode model cache.
#[cfg(any(windows,target_os = "macos", test))]
fn apply_owner_models(scope: &mut V, me: &V, peer: &str, policy: &V) {
    if !me.is_string()
        || peer.is_empty()
        || policy["provider"] != *me
        || policy["receiver"] != peer
        || policy["scope"] != "owner-native-projects"
        || policy["toolId"] != "claude"
    {
        return;
    }
    let target = if scope["toolId"] == "claude" {
        scope
    } else {
        let Some(tool) = scope["extra"]
            .as_array_mut()
            .and_then(|items| items.iter_mut().find(|x| x["toolId"] == "claude"))
        else {
            return;
        };
        tool
    };
    let Some(models) = target["models"].as_array_mut() else {
        return;
    };
    for entry in rows(&policy["models"]) {
        let Some(id) = entry["id"].as_str() else {
            continue;
        };
        if id.is_empty()
            || id.len() > 100
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
            || entry["mode"] != "agent"
            || entry["capabilities"] != json!(["text"])
            || entry["available"] != true
            || entry["evidence"] != "supportedModels"
            || entry.get("projectIds").is_some()
            || entry.get("temporary").is_some()
        {
            continue;
        }
        let model = json!({"id":id,"name":entry["name"].as_str().unwrap_or(id),"mode":"agent","capabilities":["text"],"available":true,"evidence":"supportedModels","supportedReasoningEfforts":snv_vibe::effort_levels(&entry["supportedReasoningEfforts"],""),"scope":"owner-native-projects"});
        if let Some(existing) = models.iter_mut().find(|m| m["id"] == id) {
            if existing["temporary"] == true {
                *existing = model
            }
        } else {
            models.push(model)
        }
    }
}
#[test]
fn owner_models_do_not_enter_sibling_or_passcode_scopes() {
    let original = json!({"toolId":"codex","models":[],"extra":[{"toolId":"claude","models":[],"projects":[{"path":"existing"}]}]});
    let pol = json!({"toolId":"claude","scope":"owner-native-projects","provider":"a","receiver":"b","models":[{"id":"haiku","name":"Haiku","mode":"agent","available":true,"capabilities":["text"],"evidence":"supportedModels"},{"id":"unverified"}]});
    let mut changed = original.clone();
    apply_owner_models(&mut changed, &json!("a"), "c", &pol);
    apply_owner_models(&mut changed, &json!("c"), "b", &pol);
    assert_eq!(changed, original);
    apply_owner_models(&mut changed, &json!("a"), "b", &pol);
    assert_eq!(changed["models"], json!([]));
    assert_eq!(changed["extra"][0]["models"].as_array().unwrap().len(), 1);
    assert_eq!(original["extra"][0]["models"], json!([]));
    assert_eq!(
        changed["extra"][0]["projects"],
        original["extra"][0]["projects"]
    );
}
#[test]
fn scoped_workspace_does_not_cross_devices_or_projects() {
    let entry = json!({"path":"/private/tmp/test","provider":"a","receiver":"b","approvedAt":123,
        "model":{"id":"haiku","evidence":"supportedModels","available":true,"mode":"agent","capabilities":["text"]}});
    assert!(valid_workspace(&entry, &json!("a"), "b", 124));
    assert!(!valid_workspace(&entry, &json!("a"), "c", 124));
    assert!(!valid_workspace(&entry, &json!("b"), "b", 124));
    assert!(!valid_workspace(&entry, &json!("a"), "b", 7323));
    let mut scope = json!({"id":"grant","toolId":"codex","projects":[{"path":"unchanged"}],"extra":[{"toolId":"claude","models":[],"projects":[{"path":"private"}]}]});
    apply_workspace(&mut scope, entry.clone());
    apply_workspace(&mut scope, entry);
    assert_eq!(scope["projects"][0]["path"], "unchanged");
    assert_eq!(scope["extra"][0]["projects"].as_array().unwrap().len(), 2);
    assert_eq!(scope["extra"][0]["models"].as_array().unwrap().len(), 1);
    assert_eq!(
        scope["extra"][0]["models"][0]["projectIds"],
        json!([snv_vibe::project_id("grant", "claude", "/private/tmp/test")])
    );
    assert_eq!(scope["extra"][0]["projects"][0]["path"], "private");
    assert_eq!(
        scope["extra"][0]["projects"][1]["path"],
        "/private/tmp/test"
    );
}
