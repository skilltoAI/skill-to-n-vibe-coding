mod access;
pub(crate) mod automation;
mod disclose;
mod local_vibe;
mod vibe_client;
mod vibe_history;
use crate::{AppState, config};
use anyhow::{Context, Result, bail, ensure};
use network::{link::Channel, transfer::Files, *};
use serde_json::{Value as V, json};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Manager};
use tokio::net::{TcpListener, UdpSocket};

#[derive(Clone)]
struct Auth {
    base: String,
    session: V,
}
impl Auth {
    async fn call(&self, op: &str, data: &V) -> Result<V> {
        login::post(&self.base, op, field(&self.session, "token")?, data).await
    }
    fn relay(&self) -> Result<SocketAddr> {
        Ok(field(&self.session, "relay")?.parse()?)
    }
}
#[derive(Default)]
struct Client {
    auth: Option<Auth>,
    snapshot: V,
    failed: u8,
    reset_at: u64,
    restored: bool,
    offline: bool,
    temporary: Option<(String, u64)>,
    generation: u64,
    attempts: HashSet<String>,
    inbound: HashMap<String, String>,
    vibe: HashMap<String, vibe_client::Link>,
    active: HashMap<String, tokio::task::AbortHandle>,
    windows: HashMap<String,(String,String,String,String,Option<String>)>,
    media: HashMap<String, automation::media::Endpoint>,
    files: HashMap<String, Arc<Files>>,
    retry: HashMap<String, u64>,
    error: String,
}
static CLIENT: LazyLock<Mutex<Client>> = LazyLock::new(Default::default);
fn field<'a>(v: &'a V, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .context("缺少必要字段")
}
fn local_vibe_session() -> Result<String> {
    let c = CLIENT.lock().unwrap();
    let auth = c.auth.as_ref().context("请先登录")?;
    ensure!(
        c.snapshot["enabled"] == true && auth.session["expires"].as_u64().unwrap_or(0) > now(),
        "当前会话不可用"
    );
    Ok(field(&auth.session, "token")?.to_owned())
}
fn auth() -> Result<Auth> {
    CLIENT.lock().unwrap().auth.clone().context("请先登录")
}
fn vault(k: &str) -> Result<keyring::Entry> {
    Ok(keyring::Entry::new("ai.skillto.vibe.client", k)?)
}
fn saved(k: &str) -> Result<Option<String>> {
    match vault(k)?.get_password() {
        Ok(s) => Ok(Some(s)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn store(k: &str, v: &str) -> Result<()> {
    Ok(vault(k)?.set_password(v)?)
}
fn erase(k: &str) -> Result<()> {
    match vault(k)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}
const SLOTS: [&str; 4] = ["", "desk", "map", "both"];
fn account_scope(base: &str, issuer: &str, sub: &str) -> String {
    hash(&json!([base, issuer, sub]).to_string())
}

fn scoped(a: &Auth) -> bool {
    a.session["accountScoped"] == true
}

fn slot_key(a: &Auth, slot: &str) -> Result<String> {
    ensure!(!scoped(a), "当前账号不使用旧版口令");
    ensure!(SLOTS.contains(&slot), "未知口令类型");
    Ok(if slot.is_empty() {
        "pass".into()
    } else {
        format!("pass-{slot}")
    })
}
fn peer_key(a: &Auth, target: &str, kind: &str) -> Result<String> {
    let group = match kind {
        "forward" | "reverse" => "mapping",
        "upload" | "files" => "files",
        "desktop" | "terminal" => kind,
        _ => bail!("未知业务"),
    };
    Ok(format!(
        "peer-{}",
        hash(&serde_json::to_string(&(
            &a.base,
            field(&a.session, "id")?,
            target,
            group
        ))?)
    ))
}
// The saved desktop entry can be explicitly reused for a mapping only if
// its slot permits both operations. Never send credentials back to the webview.
fn mapping_desktop_key(a: &Auth, target: &str, kind: &str) -> Result<String> {
    ensure!(
        matches!(kind, "forward" | "reverse"),
        "仅映射可复用桌面口令"
    );
    peer_key(a, target, "desktop")
}
fn secret(k: &str) -> Result<String> {
    if let Some(v) = saved(k)? {
        return Ok(v);
    }
    let v = nonce();
    store(k, &v)?;
    Ok(v)
}
fn root() -> Result<std::path::PathBuf> {
    Ok(dirs::home_dir().context("home")?.join("skillto-n-vibe"))
}
pub(crate) async fn clipboard_paths(paths:&[std::path::PathBuf])->bool{
    let paths=paths.to_vec();
    tokio::task::spawn_blocking(move||{
        let Some(root)=root().ok().and_then(|p|p.canonicalize().ok()) else{return false};
        !paths.is_empty() && paths.iter().all(|p|!p.is_symlink()&&p.canonicalize().is_ok_and(|p|p.starts_with(&root)))
    }).await.unwrap_or(false)
}
fn mapping_path(a: &Auth) -> Result<std::path::PathBuf> {
    let name = if scoped(a) {
        format!("mappings-{}.json", hash(&json!([a.base, field(&a.session, "id")?]).to_string()))
    } else {
        "mappings.json".into()
    };
    Ok(config::path().context("config")?.with_file_name(name))
}
fn mappings(a: &Auth) -> Result<Vec<Request>> {
    let path = mapping_path(a)?;
    if !path.exists() {
        return Ok(vec![]);
    }
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}
static SAVE: Mutex<()> = Mutex::new(());
fn remember(a: &Auth, r: &Request, remove: bool) -> Result<()> {
    let _guard = SAVE.lock().unwrap();
    let mut items = mappings(a)?;
    items.retain(|s| {
        !(r.service == s.service && s.target == r.target && s.entry == r.entry && s.kind == r.kind)
    });
    if !remove {
        let mut item = r.clone();
        item.resume = true;
        items.push(item);
    }
    let p = mapping_path(a)?;
    std::fs::write(&p, serde_json::to_vec(&items)?)?;
    Ok(())
}
fn grant(t: &Ticket, out: bool) -> Result<String> {
    // Include route and cap in the local consent so changing mappings.json cannot authorize charges.
    Ok(hash(&format!(
        "{}-{out}-{}-{}-{}",
        if t.request.credential.starts_with("v2-") {
            format!("{}:{}", t.key(), t.request.credential)
        } else {
            t.key()
        },
        t.request.route,
        t.request.limit,
        secret("credential-version")?
    )))
}
pub(crate) fn end_device(id:String){
 tauri::async_runtime::spawn(async move{
 let Ok(a)=auth() else{return};
 let job={
    let mut c=CLIENT.lock().unwrap();
    c.media.remove(&id);
    c.windows.remove(&id);
    c.active.remove(&id)
 };
 if let Some(job)=job {job.abort();let _=a.call("stop",&json!({"id":id})).await;}
 });
}
pub(crate) fn retry_desktop(target:String,old:String,credential:String) {
    tauri::async_runtime::spawn(async move {
        let key=format!("desktop:{old}");
        let a={
            let mut c=CLIENT.lock().unwrap();
            if c.offline || c.active.contains_key(&old) || c.retry.get(&key).is_some_and(|until|*until>now()) {return}
            let Some(a)=c.auth.clone() else{return};
            if !c.snapshot["devices"].as_array().is_some_and(|ds|ds.iter().any(|d|d["id"]==target && now().saturating_sub(d["last_seen"].as_u64().unwrap_or(0))<15)){return}
            c.retry.insert(key.clone(),now()+45);
            a
        };
        let result=async {
            let (id,pwd)=access::peer(&a,&target,"desktop",None)?;
            ensure!(id==credential,"授权已变更");
            let request=serde_json::from_value(json!({"target":target,"kind":"desktop","route":"direct","credential":id}))?;
            let res=launch(a,request,pwd,false).await?;
            if crate::device_window::replace(&target,&old,&res).is_err(){
                end_device(field(&res,"id")?.to_owned());
            }
            Ok::<_,anyhow::Error>(())
        }.await;
        let mut c=CLIENT.lock().unwrap();
        if result.is_ok(){ c.retry.remove(&key); }else{ c.retry.insert(key,now()+5); }
    });
}
fn close_all() {close_channels(false)}
fn close_channels(offline:bool) {
    if offline {crate::device_window::offline()}else{crate::device_window::clear()}
    automation::happy::clear();
    let mut c = CLIENT.lock().unwrap();
    c.generation += 1;
    for (_, job) in c.active.drain() {
        job.abort();
    }
    c.vibe.clear();
    vibe_client::shutdown();
    c.files.clear();
    c.windows.clear();
    c.media.clear();
    c.inbound.clear();
    c.temporary = None;
    c.failed = 0;
    config::relays::apply(vec![]);
}
async fn incoming(app: AppHandle, a: Auth, t: Ticket) -> Result<()> {
    static TEMP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _reservation = if t.request.temporary {
        Some(TEMP.try_lock().context("一次性口令正在验证")?)
    } else {
        None
    };
    let (generation, pwd) = {
        let mut c = CLIENT.lock().unwrap();
        ensure!(
            credential_allows(&t.request.credential, &t.request.kind),
            "此口令无该业务权限"
        );
        if now() >= c.reset_at {
            c.failed = 0;
            c.reset_at = now() + 60;
        }
        ensure!(c.failed < 5, "验证过于频繁，请稍后重试");
        let checked = if t.request.credential.starts_with("v2-") {
            Some(access::local(&a, &t)?)
        } else {
            None
        };
        let password = if let Some(secret) = &t.owner_secret {
            secret.clone()
        } else if t.request.resume {
            if checked.is_none() {
                ensure!(
                    saved(&slot_key(&a, &t.request.credential)?)?.is_some(),
                    "原口令已撤销"
                );
            }
            saved(&grant(&t, false)?)?.context("映射授权失效")?
        } else if t.request.temporary {
            let (pwd, expires) = c.temporary.clone().context("无临时口令")?;
            ensure!(expires > now());
            pwd
        } else {
            if let Some(p) = checked {
                p
            } else {
                saved(&slot_key(&a, &t.request.credential)?)?.context("未设置该权限的口令")?
            }
        };
        c.failed += 1;
        (c.generation, password)
    };
    let info = if matches!(t.request.kind.as_str(), "desktop" | "terminal") {
        let state = app.state::<AppState>();
        let hub = state.hub.borrow();
        let h = &hub.host;
        let server = config::ServerChoice::of(&config::link());
        if t.request.kind == "terminal" {
            ensure!(h.remote_terminal == Some(true), "本机未开启终端")
        }
        serde_json::to_vec(
            &json!({"automationV1":true,"clipboardV2":true,"code":format!("{:06}",h.code.context("本机未就绪")?),"pairing":h.pairing.as_ref().context("配对未就绪")?,"fingerprint":server.fingerprint}),
        )?
    } else {
        Vec::new()
    };
    let ch = link::bounded(
        a.relay()?,
        field(&a.session, "cert")?,
        &t,
        false,
        &pwd,
        &info,
    )
    .await?;
    let mut expires = 0;
    {
        let mut c = CLIENT.lock().unwrap();
        ensure!(generation == c.generation);
        c.failed = 0;
        if t.request.temporary {
            ensure!(
                c.temporary
                    .as_ref()
                    .is_some_and(|(p, exp)| p == &pwd && *exp > now()),
                "一次性口令已失效"
            );
            expires = c.temporary.take().unwrap().1;
        }
        if t.request.credential.starts_with("v2-") {
            access::local(&a, &t)?;
        }
    }
    let id = t.id.clone();
    let inline = inline_service(&t.src, &t.request)?.is_some();
    let temp = t.request.temporary;

    if let Err(e) = attach(t, ch, generation, Some(app)).await {
        if temp {
            let mut c = CLIENT.lock().unwrap();
            if c.generation == generation && c.temporary.is_none() {
                c.temporary = Some((pwd, expires))
            }
        }
        return Err(e);
    }
    if inline {
        a.call("mappingReady", &json!({"id":id})).await?;
    }
    Ok(())
}
async fn launch(a: Auth, r: Request, pwd: String, quick: bool) -> Result<V> {
    ensure!(
        r.resume
            || !pwd.is_empty()
            || access::is_owner(&CLIENT.lock().unwrap().snapshot, &r.target, &r.credential),
        "请输入目标设备口令"
    );
    let generation = CLIENT.lock().unwrap().generation;
    let t: Ticket = serde_json::from_value(a.call("start", &serde_json::to_value(r)?).await?)?;
    ensure!(
        t.owner_secret.is_some() || t.request.resume || !pwd.is_empty(),
        "AUTH_CHANGED"
    );
    let pwd = if let Some(secret) = &t.owner_secret {
        secret.clone()
    } else if t.request.resume {
        saved(&grant(&t, true)?)?.context("需重新授权")?
    } else {
        pwd
    };
    let cache = if quick || t.request.temporary || t.request.resume {
        None
    } else {
        Some(peer_key(&a, &t.request.target, &t.request.kind)?)
    };
    let res = link::bounded(a.relay()?, field(&a.session, "cert")?, &t, true, &pwd, &[]).await;
    match res {
        Ok(ch) => {
            let slot = t.request.credential.clone();
            let id = t.id.clone();
            let inline = inline_service(&t.src, &t.request)?.is_some();
            let original = t.request.clone();
            let mut result = match attach(t, ch, generation, None).await {
                Ok(v) => v,
                Err(e) => {
                    let _ = a.call("stop", &json!({"id":id})).await;
                    return Err(e);
                }
            };
            if inline {
                let mut ready = false;
                for _ in 0..12 {
                    match a.call("mappingTest", &json!({"id":id})).await {
                        Ok(v) if v["ready"] == true => {
                            ready = true;
                            break;
                        }
                        Err(_) => break,
                        _ => tokio::time::sleep(Duration::from_millis(250)).await,
                    }
                }
                if !ready {
                    let _ = a.call("stop", &json!({"id":id})).await;
                    if original.remember && !original.resume {
                        remember(&a, &original, true)?;
                    }
                    bail!(
                        "对端未确认映射就绪，请检查端口占用、口令和服务 / Peer did not confirm mapping"
                    )
                }
                result["ready"] = json!(true);
            }
            if let Some(k) = cache.filter(|_| !slot.starts_with("v2-")) {
                if store(&k, &serde_json::to_string(&(slot, pwd))?).is_err() {
                    result["cacheFailed"] = json!(true);
                }
            }
            Ok(result)
        }
        Err(e) => {
            let _ = a.call("stop", &json!({"id":t.id})).await;
            let route = if t.request.route == "direct" {
                "P2P 直连"
            } else {
                "东京中继"
            };
            if t.request.kind == "reverse" && format!("{e:#}").contains("session end") {
                bail!(
                    "{route}反向映射未建立。请确认使用目标设备 {} 的口令和对应权限，并在目标设备查看本机安全提示、检查入口 127.0.0.1:{} 是否被占用。",
                    t.request.target,
                    t.request.entry
                )
            }
            bail!("{route}失败。{e:#}")
        }
    }
}
async fn attach(t: Ticket, ch: Channel, generation: u64, host: Option<AppHandle>) -> Result<V> {
    let out = ch.outgoing;
    let id = t.id.clone();
    let kind = t.request.kind.as_str();
    if kind == "vibe" {
        return vibe_client::attach(t, ch, generation);
    }
    let mut ret = json!({"id":id});
    let mut listener = None;
    let mut socket = None;
    let mut port = 0;
    let mut datagram = false;
    let media = matches!(kind, "desktop" | "terminal");
    if media {
        if out {
            let info: V = serde_json::from_slice(&ch.info)?;
            let local = UdpSocket::bind("127.0.0.1:0").await?;
            let addr = local.local_addr()?.to_string();
            config::relays::add_ephemeral(config::relays::Relay {
                name: t.request.target.clone(),
                server: addr.clone(),
                fingerprint: field(&info, "fingerprint")?.into(),
                remembered: None,
            });

            socket = Some(local);
            ret = json!({"id":id,"extension":info["automationV1"],"code":info["code"],"pairing":info["pairing"],"server":addr});
        } else {
            port = config::link().server.parse::<SocketAddr>()?.port();
        }
        datagram = true;
    } else if t.service.is_some() {
        let list: Vec<Service> =
            serde_json::from_value(CLIENT.lock().unwrap().snapshot["services"].clone())?;
        let (entry, udp, p) = agent::ports(&t, out, &list)?;
        port = p;
        datagram = udp;
        if entry {
            if udp {
                socket = Some(
                    UdpSocket::bind(("127.0.0.1", p))
                        .await
                        .with_context(|| format!("本机 UDP 入口 {p} 无法监听，请检查端口占用"))?,
                )
            } else {
                listener = Some(
                    TcpListener::bind(("127.0.0.1", p))
                        .await
                        .with_context(|| format!("本机 TCP 入口 {p} 无法监听，请检查端口占用"))?,
                )
            }
        }
    }
    let mut policy=airhand_link::enterprise::ClipboardPolicy::default();
    if !out && kind=="desktop" {
        policy.extended=true;
        policy.direct=t.request.route=="direct";
        if t.owner_secret.is_some(){
            policy.upload=true;policy.download=true;
        } else if t.request.credential.starts_with("v2-") {
            if let Some(g)=access::records(&auth()?,"")?.into_iter().find(|g|g["id"]==t.request.credential){
                policy.download=access::permits(&g,"files",None);
                policy.upload=access::permits(&g,"upload",None);
            }
        }
    }
    let mut c = CLIENT.lock().unwrap();
    ensure!(generation == c.generation);
    c.error.clear();
    if t.request.remember && !t.request.resume {
        store(&grant(&t, out)?, &ch.grant)?;
        if out {
            remember(c.auth.as_ref().context("请先登录")?, &t.request, false)?;
        }
    }
    let term = kind == "terminal";
    let write = kind == "upload";
    let files = matches!(kind, "files" | "upload");
    let relay = ret["server"].as_str().map(String::from);
    if let Some(addr)=&relay{
        c.windows.insert(id.clone(), (t.request.target.clone(),kind.to_string(),t.request.route.clone(),addr.clone(),
            (kind=="desktop" && t.request.route=="direct" && !t.request.temporary)
                .then(||t.request.credential.clone())));
    }
    if media && out && ret["extension"] == true {
        c.media
            .insert(id.clone(), automation::media::Endpoint::new(&ch));
    }
    let http = if !out && kind == "forward" || out && kind == "reverse" {
        t.service
            .as_ref()
            .filter(|s| s.id.starts_with("inline:") && s.name == "http")
            .map(|_| t.request.entry)
    } else {
        None
    };
    if !out {
        c.inbound.insert(id.clone(), t.request.credential.clone());
    }
    let sid = id.clone();
    struct Cleanup(Option<String>);
    impl Drop for Cleanup{
        fn drop(&mut self){
            if let Some(server)=self.0.take(){config::relays::remove_ephemeral(&server);}
        }
    }
    let cleanup=Cleanup(relay);
    let job = tokio::spawn(async move {
        let _cleanup=cleanup;
        let r: Result<()> = async {
            if files {
                let f = Arc::new(Files::new(ch, write));
                if out {
                    CLIENT.lock().unwrap().files.insert(sid.clone(), f.clone());
                    f.channel.conn.closed().await;
                    Ok(())
                } else {
                    f.serve(&transfer::root(&root()?)?).await
                }
            } else if media {
                let session=Arc::new(std::sync::atomic::AtomicU64::new(0));
                let track=session.clone();
                let stream=agent::udp_guarded(&ch,socket,port, move |p|airhand_link::enterprise::grant_policy(p,term,track.clone(),policy));
                if let Some(app)=host{tokio::select!{v=stream=>v,v=automation::media::serve(&app,&ch,term,session)=>v}}else{stream.await}
            } else if datagram {
                agent::udp(&ch, socket, port).await
            } else {
                agent::tcp_mode(&ch, listener, port,http).await
            }
        }
        .await;
        let mut c = CLIENT.lock().unwrap();
        c.windows.remove(&sid);
        c.media.remove(&sid);
        c.files.remove(&sid);
        c.active.remove(&sid);
        c.inbound.remove(&sid);
        if let Err(e) = r {
            c.error = format!("传输通道已关闭 · {e:#}");
        }
    });
    c.active.insert(id, job.abort_handle());
    Ok(ret)
}
async fn poll(app: AppHandle, mut a: Auth) {
    let mut pending = HashMap::new();
    let _ = access::init(&a);
    let mut last = now();
    loop {
        if CLIENT
            .lock()
            .unwrap()
            .auth
            .as_ref()
            .is_none_or(|x| x.session != a.session)
        {
            break;
        }
        let res = a
            .call(
                "status",
                &json!({"platform":std::env::consts::OS,"pairVersion":3,"vibeVersion":1}),
            )
            .await;
        if CLIENT
            .lock()
            .unwrap()
            .auth
            .as_ref()
            .is_none_or(|x| x.session != a.session)
        {
            break;
        }
        if let Ok(mut status) = res {
            last = now();
            let tickets: Vec<Ticket> =
                serde_json::from_value(status["tickets"].take()).unwrap_or_default();
            let enabled = status["enabled"] == true;
            if let Some(rows) = status["sessions"].as_array_mut() {
                for s in rows {
                    if s["inline_spec"].is_string() {
                        s["service"] = s["inline_spec"].take();
                    }
                }
            }
            access::owners(&mut status);
            let requests = status["pairRequests"].take();
            {
                let mut c = CLIENT.lock().unwrap();
                if c.auth.as_ref().is_none_or(|x| x.session != a.session) {
                    break;
                }
                if c.offline {
                    c.error.clear();
                    c.offline = false;
                }
                if enabled && status["cert"].is_string() && status["relay"].is_string() {
                    a.session["cert"] = status["cert"].take();
                    a.session["relay"] = status["relay"].take();
                    c.auth = Some(a.clone());
                }
                if let Some(active) = status["active"].as_array() {
                    let stale = c
                        .active
                        .keys()
                        .filter(|id| {
                            c.snapshot["active"]
                                .as_array()
                                .is_some_and(|old| old.iter().any(|v| v == *id))
                                && !active.iter().any(|v| v == *id)
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    for id in stale {
                        if c.vibe.contains_key(&id) {
                            continue;
                        }
                        if let Some(f) = c.files.remove(&id) {
                            f.channel.conn.close(0u32.into(), b"revoked");
                        }
                        c.windows.remove(&id);
                        if let Some(job) = c.active.remove(&id) {
                            job.abort();
                        }
                        c.inbound.remove(&id);
                    }
                }
                c.snapshot = status;
                c.attempts.retain(|k| tickets.iter().any(|t| &t.id == k));
            }
            vibe_client::maintain(&a);
            for t in tickets {
                if !CLIENT.lock().unwrap().attempts.insert(t.id.clone()) {
                    continue;
                }
                let app = app.clone();
                let a = a.clone();
                tokio::spawn(async move {
                    let id = t.id.clone();
                    if let Err(e) = incoming(app, a.clone(), t).await {
                        CLIENT.lock().unwrap().error = e.to_string();
                        let _ = a.call("stop", &json!({"id":id})).await;
                    }
                });
            }
            if enabled {
                let _ = access::poll(&a, requests, &mut pending).await;
                for mut item in mappings(&a).unwrap_or_default() {
                    if !CLIENT.lock().unwrap().snapshot["devices"]
                        .as_array()
                        .is_some_and(|ds| {
                            ds.iter().any(|d| {
                                d["id"] == item.target
                                    && now().saturating_sub(d["last_seen"].as_u64().unwrap_or(0))
                                        < 15
                            })
                        })
                    {
                        continue;
                    }
                    if item.credential.starts_with("v2-")
                        && !access::available(&a, &item.target, &item.credential).unwrap_or(false)
                    {
                        let spec =
                            inline_service(field(&a.session, "id").unwrap_or_default(), &item)
                                .ok()
                                .flatten();
                        let Some(svc) = spec else { continue };
                        let Ok((new_id, pwd)) = access::peer(
                            &a,
                            &item.target,
                            &item.kind,
                            Some((&svc.protocol, svc.port)),
                        ) else {
                            continue;
                        };
                        let prior = Ticket {
                            src: field(&a.session, "id").unwrap_or_default().to_owned(),
                            id: String::new(),
                            request: item.clone(),
                            service: None,
                            token: String::new(),
                            expires: 0,
                            owner_secret: None,
                        };
                        if !grant(&prior, true)
                            .ok()
                            .and_then(|k| saved(&k).ok().flatten())
                            .is_some()
                        {
                            continue;
                        }
                        let key = format!(
                            "rebind-{}-{}-{}-{}",
                            item.target, item.entry, item.kind, new_id
                        );
                        let mut c = CLIENT.lock().unwrap();
                        if c.retry.get(&key).is_some_and(|n| *n > now()) {
                            continue;
                        }
                        c.retry.insert(key, now() + 45);
                        drop(c);
                        item.resume = false;
                        item.credential = new_id;
                        let auth = a.clone();
                        tokio::spawn(async move {
                            let _ = launch(auth, item, pwd, false).await;
                        });
                        continue;
                    }
                    let plan = CLIENT.lock().unwrap().snapshot["membership"]["plan"]
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    if plan != "relay" && !(plan == "direct" && item.route == "direct") {
                        continue;
                    }
                    let key = serde_json::to_string(&item).unwrap();
                    let retry = {
                        let mut c = CLIENT.lock().unwrap();
                        let busy = c.snapshot["sessions"].as_array().is_some_and(|sessions| {
                            sessions.iter().any(|s| {
                                s["ended"].is_null()
                                    && s["src"] == c.snapshot["id"]
                                    && s["dst"] == item.target
                                    && s["kind"] == item.kind
                                    && s["entry"] == item.entry
                                    && s["service"] == json!(item.service)
                            })
                        });
                        if busy || c.retry.get(&key).is_some_and(|n| *n > now()) {
                            false
                        } else {
                            c.retry.insert(key, now() + 45);
                            true
                        }
                    };
                    if retry && item.resume && item.remember {
                        let a = a.clone();
                        tokio::spawn(async move {
                            let _ = launch(a, item, String::new(), false).await;
                        });
                    }
                }
            }
        } else if res.as_ref().is_err_and(login::expired)
            || a.session["expires"].as_u64().unwrap_or(0) <= now()
        {
            close_all();
            let mut c = CLIENT.lock().unwrap();
            let _ = erase("login");
            c.auth = None;
            c.snapshot = V::Null;
            c.error = "登录已过期或已被撤销，请重新登录".into();
            break;
        } else if now().saturating_sub(last) > 30 && !CLIENT.lock().unwrap().offline {
            close_channels(true);
            let mut c = CLIENT.lock().unwrap();
            c.offline = true;
            c.snapshot = V::Null;
            c.error = "控制服务暂时不可达，正在自动重连".into();
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
#[tauri::command]
pub async fn company(
    app: AppHandle,
    window: tauri::WebviewWindow,
    op: String,
    data: V,
) -> Result<V, String> {
    if crate::device_window::child() || window.label() != crate::CONSOLE {
        return Err("仅限主窗口".into());
    }
    let result = dispatch(app, &op, data).await;
    if op == "login" {
        let _ = window.set_focus();
    }
    result.map_err(|e| e.to_string())
}
async fn dispatch(app: AppHandle, op: &str, data: V) -> Result<V> {
    if let Some(action) = op.strip_prefix("access.") {
        return access::dispatch(action, data).await;
    }
    if op.starts_with("ai.") {
        return automation::ui(&app, op, data).await;
    }
    match op {
        "vibeDecision" => {
            local_vibe_session()?;
            vibe_client::approve(&data)
        }
        "vibeRoute" => {
            local_vibe_session()?;
            vibe_client::route(&data)
        }
        "vibePolicy" => {
            local_vibe_session()?;
            auth()?.call(op, &json!({"mask":data["mask"]})).await
        }
        "vibeModels" => {
            let session = local_vibe_session()?;
            let tool = data["tool"].as_str().unwrap_or("codex");
            ensure!(
                tool != "claude" || data["confirmed"] == true,
                "PERMISSION_DENIED"
            );
            let models = vibe_client::models(tool).await?;
            ensure!(session == local_vibe_session()?, "AUTH_CHANGED");
            if tool == "claude" {
                let c=CLIENT.lock().unwrap();
                let a=c.auth.as_ref().context("LOGIN_REQUIRED")?;
                ensure!(a.session["token"]==session,"AUTH_CHANGED");
                let me = a.session["id"].clone();
                #[cfg(any(windows,target_os="macos"))]
                vibe_client::persist_models(&c,&me,&models)?;
                *vibe_client::CLAUDE_LIST.lock().unwrap() = Some((me, models.clone()));
            }
            Ok(json!(models))
        }
        "vibeCatalog" | "vibeProjects" | "vibeSessions" => {
            vibe_client::request(&op[4..].to_ascii_lowercase(), &data).await
        }
        "localVibe" | "vibeHistory" => {
            let session = local_vibe_session()?;
            let report = if op == "localVibe" {
                tokio::task::spawn_blocking(local_vibe::scan).await??
            } else {
                tokio::task::spawn_blocking(move || vibe_history::read(&data))
                    .await?
                    .map_err(|_| anyhow::anyhow!("无法读取本地历史索引"))?
            };
            ensure!(session == local_vibe_session()?, "登录状态已变更");
            Ok(report)
        }
        "status" => {
            let mut c = CLIENT.lock().unwrap();
            if !c.restored && c.auth.is_none() {
                if let Some(raw) = saved("login")? {
                    let session: V = serde_json::from_str(&raw)?;
                    if session["expires"].as_u64().unwrap_or(0) > now() {
                        let a = Auth {
                            base: field(&session, "base")?.into(),
                            session,
                        };
                        c.auth = Some(a.clone());
                        tokio::spawn(poll(app, a));
                    } else {
                        erase("login")?;
                    }
                }
                c.restored = true;
            }
            let mut s = if c.snapshot.is_object() {
                c.snapshot.clone()
            } else {
                json!({})
            };
            s["signed"] = json!(c.auth.is_some());
            s["offline"] = json!(c.offline);
            s["error"] = json!(c.error);
            s["connecting"] = json!(c.auth.is_some() && c.snapshot.is_null());
            let mut slots = Vec::new();
            if let Some(a) = &c.auth {
                s["saved"] = json!(mappings(a)?);
                if !scoped(a) {
                    for slot in SLOTS {
                        if saved(&slot_key(a, slot)?)?.is_some() {
                            slots.push(slot)
                        }
                    }
                }
            } else {
                s["saved"] = json!([]);
            }
            s["slots"] = json!(slots);
            if c.auth.is_some() {
                s["vibeApprovals"] = json!(vibe_client::approvals());
                s["vibeIsolation"] = json!(vibe_client::notice());
            }
            if let Some(a) = &c.auth {
                access::summary(a, &mut s)?;
            }
            s["root"] = json!(root()?);
            s["tempActive"] = json!(c.temporary.as_ref().is_some_and(|(_, exp)| *exp > now()));
            s["local"] = json!(c.active.keys().collect::<Vec<_>>());
            Ok(s)
        }
        "login" => {
            let base = field(&data, "base")?.trim_end_matches('/').to_string();
            let issuer = option_env!("SNV_ISSUER").unwrap_or("https://www.skillto.ai");
            static SIGNIN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
            let _guard = SIGNIN.try_lock().context("已有登录正在进行")?;
            ensure!(CLIENT.lock().unwrap().auth.is_none(), "请先退出当前账号");
            let selected = std::sync::OnceLock::new();
            let mut session = login::signin_with_identity(
                &base,
                issuer,
                &crate::sysinfo::host_identity().0,
                |sub| {
                    let scope = account_scope(&base, issuer, sub);
                    let slot = format!("identity-{scope}");
                    let owner = saved("identity-owner")?;
                    // Older builds only stored one key and no subject. Never
                    // infer its owner from a failed registration.
                    let mut alternative = None;
                    let (key, legacy) = if owner.as_deref() == Some(&scope) {
                        (saved("identity")?.context("原设备密钥不可用")?, true)
                    } else if let Some(key) = saved(&slot)? {
                        (key, false)
                    } else if owner.is_none() && let Some(key) = saved("identity")? {
                        // Keep the candidate stable across interrupted registrations.
                        alternative = Some(secret(&format!("pending-{scope}"))?);
                        (key, true)
                    } else {
                        let key = match saved(&format!("pending-{scope}"))? {
                            Some(key) => { store(&slot, &key)?; key }
                            None => secret(&slot)?,
                        };
                        (key, false)
                    };
                    let decode = |key: &str| -> Result<[u8; 32]> {
                        ensure!(key.len() == 64 && key.is_ascii(), "设备密钥格式无效");
                        let mut bytes = [0u8; 32];
                        for (i, b) in bytes.iter_mut().enumerate() {
                            *b = u8::from_str_radix(&key[i * 2..i * 2 + 2], 16)?;
                        }
                        Ok(bytes)
                    };
                    let keys = (decode(&key)?, alternative.as_deref().map(decode).transpose()?);
                    ensure!(selected.set((scope, legacy, alternative)).is_ok());
                    Ok(keys)
                },
                |url| Ok(open::that(url)?),
                |session| {
                    let (scope, legacy, alternative) = selected.get().context("未选择设备身份")?;
                    if session["used_account_identity"] == true {
                        store(&format!("identity-{scope}"), alternative.as_deref().context("缺少账号密钥")?)?;
                    } else if alternative.is_some() {
                        store("identity-owner", scope)?;
                    }
                    store("login", &json!({
                        "base": base, "token": session["token"], "id": session["id"],
                        "accountScoped": !*legacy || session["used_account_identity"] == true, "expires": session["expires"]
                    }).to_string())
                    .context("设备已通过验证，但无法保存登录会话。请检查系统钥匙串或凭据管理器后重试。")
                },
            )
            .await?;
            session["accountScoped"] = json!(session["used_account_identity"] == true || !selected.get().context("未选择设备身份")?.1);
            let a = Auth { base, session };
            CLIENT.lock().unwrap().auth = Some(a.clone());
            tokio::spawn(poll(app, a));
            Ok(json!({}))
        }
        "share" | "unshare" | "rename" | "quote" => auth()?.call(op, &data).await,
        "checkout" => {
            let response = auth()?.call("checkout", &data).await?;
            let raw = field(&response, "checkout_url")?;
            let url = tauri::Url::parse(raw)?;
            ensure!(
                url.scheme() == "https"
                    && matches!(
                        url.host_str(),
                        Some(
                            "www.skillto.ai"
                                | "skillto.ai"
                                | "checkout.stripe.com"
                                | "www.creem.io"
                                | "creem.io"
                        )
                    )
            );
            open::that(url.as_str())?;
            Ok(json!({}))
        }
        "mappingDesktop" => {
            let key =
                mapping_desktop_key(&auth()?, field(&data, "target")?, field(&data, "kind")?)?;
            let Some(raw) = saved(&key)? else {
                return Ok(V::Null);
            };
            let (slot, _): (String, String) = serde_json::from_str(&raw)?;
            if !matches!(slot.as_str(), "" | "both") {
                return Ok(V::Null);
            }
            Ok(json!({"slot":slot}))
        }
        "peer" | "forgetPeer" => {
            let k = peer_key(&auth()?, field(&data, "target")?, field(&data, "kind")?)?;
            if op == "forgetPeer" {
                erase(&k)?;
                return Ok(V::Null);
            }
            let Some(raw) = saved(&k)? else {
                return Ok(V::Null);
            };
            let (slot, _): (String, String) = serde_json::from_str(&raw)?;
            Ok(json!({"slot":slot}))
        }
        "temporary" => {
            let pwd = format!("{:08}", rand::random_range(0..100000000));
            let mut c = CLIENT.lock().unwrap();
            c.failed = 0;
            c.temporary = Some((pwd.clone(), now() + 600));
            Ok(json!({"code":pwd}))
        }
        "window.focus" => {
            auth()?;
            Ok(json!(crate::device_window::focus(field(&data,"target")?,field(&data,"kind")?)?))
        }
        "window.open" => {
            auth()?;
            let res=&data["res"];
            let (target,kind,line,server,retry)=CLIENT.lock().unwrap().windows.get(field(res,"id")?).cloned().context("会话已失效")?;
            ensure!(server==field(res,"server")?,"会话不匹配");
            crate::device_window::open(app,target,kind,line,res.clone(),retry).await?;
            Ok(V::Null)
        }
        "start" => {
            let mut r: Request = serde_json::from_value(data["request"].clone())?;
            ensure!(r.kind != "vibe", "请使用独立 Vibe 配对");
            if data["autoCredential"] == true && !r.temporary {
                let a = auth()?;
                let svc = inline_service(field(&a.session, "id")?, &r)?;
                let (id, pwd) = access::peer(
                    &a,
                    &r.target,
                    &r.kind,
                    svc.as_ref().map(|s| (s.protocol.as_str(), s.port)),
                )?;
                r.credential = id;
                ensure!(!r.resume);
                return launch(a, r, pwd, false).await;
            }
            ensure!(!r.resume);
            let a = auth()?;
            ensure!(
                credential_allows(&r.credential, &r.kind),
                "该口令类型无此权限"
            );
            let quick = data["quick"] == true;
            if quick {
                ensure!(
                    matches!(r.kind.as_str(), "desktop" | "terminal" | "files" | "upload")
                        && !r.remember
                );
                field(&data, "password")?;
            }
            let pwd = match field(&data, "password") {
                Ok(p) => p.into(),
                Err(_) if !r.temporary => {
                    let key = if data["useDesktop"] == true {
                        ensure!(
                            matches!(r.credential.as_str(), "" | "both"),
                            "桌面口令不允许映射"
                        );
                        mapping_desktop_key(&a, &r.target, &r.kind)?
                    } else {
                        peer_key(&a, &r.target, &r.kind)?
                    };
                    let raw = saved(&key)?.context("请输入目标口令")?;
                    let (slot, pwd): (String, String) = serde_json::from_str(&raw)?;
                    ensure!(slot == r.credential, "请输入该权限的口令");
                    pwd
                }
                _ => bail!("请输入临时口令"),
            };
            launch(a, r, pwd, quick).await
        }
        "forget" => {
            remember(&auth()?, &serde_json::from_value(data)?, true)?;
            Ok(json!({}))
        }
        "file" => {
            let f = CLIENT
                .lock()
                .unwrap()
                .files
                .get(field(&data, "id")?)
                .cloned()
                .context("文件会话未连接")?;
            f.request(&transfer::root(&root()?)?, data["request"].clone())
                .await
        }
        "folder" => {
            let p = root()?;
            std::fs::create_dir_all(&p)?;
            open::that(p)?;
            Ok(json!({}))
        }
        "logout" => {
            let a = auth()?;
            if let Err(error) = a.call("logout", &json!({})).await {
                if !login::expired(&error) {
                    return Err(error.context("服务端未确认退出，请检查网络后重试"));
                }
            }
            close_all();
            erase("login")?;
            {
                let mut c = CLIENT.lock().unwrap();
                *c = Client {
                    generation: c.generation,
                    restored: true,
                    ..Default::default()
                };
            }
            Ok(json!({}))
        }
        "publish" | "unpublish" | "stop" => auth()?.call(op, &data).await,
        _ => bail!("不支持的操作"),
    }
}
