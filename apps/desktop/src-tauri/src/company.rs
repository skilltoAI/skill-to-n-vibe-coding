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
    temporary: Option<(String, u64)>,
    generation: u64,
    attempts: HashSet<String>,
    active: HashMap<String, tokio::task::AbortHandle>,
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
fn mappings() -> Result<Vec<Request>> {
    let path = config::path()
        .context("config")?
        .with_file_name("mappings.json");
    if !path.exists() {
        return Ok(vec![]);
    }
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}
static SAVE: Mutex<()> = Mutex::new(());
fn remember(r: &Request, remove: bool) -> Result<()> {
    let _guard = SAVE.lock().unwrap();
    let mut items = mappings()?;
    items.retain(|s| {
        !(r.service == s.service && s.target == r.target && s.entry == r.entry && s.kind == r.kind)
    });
    if !remove {
        let mut item = r.clone();
        item.resume = true;
        items.push(item);
    }
    let p = config::path()
        .context("config")?
        .with_file_name("mappings.json");
    std::fs::write(&p, serde_json::to_vec(&items)?)?;
    Ok(())
}
fn grant(t: &Ticket, out: bool) -> Result<String> {
    // Include route and cap in the local consent so changing mappings.json cannot authorize charges.
    Ok(hash(&format!(
        "{}-{out}-{}-{}-{}",
        t.key(),
        t.request.route,
        t.request.limit,
        secret("credential-version")?
    )))
}
fn close_all() {
    let mut c = CLIENT.lock().unwrap();
    c.generation += 1;
    for (_, job) in c.active.drain() {
        job.abort();
    }
    c.files.clear();
    c.temporary = None;
    c.failed = 0;
    config::relays::apply(vec![]);
}
async fn incoming(app: AppHandle, a: Auth, t: Ticket) -> Result<()> {
    let (generation, pwd) = {
        let mut c = CLIENT.lock().unwrap();
        ensure!(c.failed < 5, "验证已暂停，请在本机更换口令");
        let password = if t.request.resume {
            saved(&grant(&t, false)?)?.context("映射授权失效")?
        } else if t.request.temporary {
            let (pwd, expires) = c.temporary.take().context("无临时口令")?;
            ensure!(expires > now());
            pwd
        } else {
            saved("pass")?.context("尚未设置独立口令")?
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
            &json!({"code":format!("{:06}",h.code.context("本机未就绪")?),"pairing":h.pairing.as_ref().context("配对未就绪")?,"fingerprint":server.fingerprint}),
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
    {
        let mut c = CLIENT.lock().unwrap();
        ensure!(generation == c.generation);
        c.failed = 0;
    }
    attach(t, ch, generation).await?;
    Ok(())
}
async fn launch(a: Auth, r: Request, pwd: String) -> Result<V> {
    ensure!(r.resume || !pwd.is_empty(), "请输入目标设备口令");
    let generation = CLIENT.lock().unwrap().generation;
    let t: Ticket = serde_json::from_value(a.call("start", &serde_json::to_value(r)?).await?)?;
    let pwd = if t.request.resume {
        saved(&grant(&t, true)?)?.context("需重新授权")?
    } else {
        pwd
    };
    let res = link::bounded(a.relay()?, field(&a.session, "cert")?, &t, true, &pwd, &[]).await;
    match res {
        Ok(ch) => attach(t, ch, generation).await,
        Err(e) => {
            let _ = a.call("stop", &json!({"id":t.id})).await;
            Err(e.context("连接失败，请检查目标在线状态、口令、线路与余额"))
        }
    }
}
async fn attach(t: Ticket, ch: Channel, generation: u64) -> Result<V> {
    let out = ch.outgoing;
    let id = t.id.clone();
    let kind = t.request.kind.as_str();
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
            let mut relays = config::relays::current();
            relays.push(config::relays::Relay {
                name: t.request.target.clone(),
                server: addr.clone(),
                fingerprint: field(&info, "fingerprint")?.into(),
                remembered: None,
            });
            config::relays::apply(relays);
            socket = Some(local);
            ret = json!({"id":id,"code":info["code"],"pairing":info["pairing"],"server":addr});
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
                socket = Some(UdpSocket::bind(("127.0.0.1", p)).await?)
            } else {
                listener = Some(TcpListener::bind(("127.0.0.1", p)).await?)
            }
        }
    }
    let mut c = CLIENT.lock().unwrap();
    ensure!(generation == c.generation);
    c.error.clear();
    if t.request.remember && !t.request.resume {
        store(&grant(&t, out)?, &ch.grant)?;
        if out {
            remember(&t.request, false)?;
        }
    }
    let term = kind == "terminal";
    let write = kind == "upload";
    let files = matches!(kind, "files" | "upload");
    let relay = ret["server"].as_str().map(String::from);
    let sid = id.clone();
    let job = tokio::spawn(async move {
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
                agent::udp_guarded(&ch, socket, port, move |p| {
                    airhand_link::enterprise::grant(p, term)
                })
                .await
            } else if datagram {
                agent::udp(&ch, socket, port).await
            } else {
                agent::tcp(&ch, listener, port).await
            }
        }
        .await;
        if let Some(server) = relay {
            let mut list = config::relays::current();
            list.retain(|item| item.server != server);
            config::relays::apply(list);
        }
        let mut c = CLIENT.lock().unwrap();
        c.files.remove(&sid);
        c.active.remove(&sid);
        if r.is_err() {
            c.error = "连接已结束，请检查线路、权限与额度".into();
        }
    });
    c.active.insert(id, job.abort_handle());
    Ok(ret)
}
async fn poll(app: AppHandle, a: Auth) {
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
        let res = a.call("status", &json!({})).await;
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
            let approved = status["approved"] == true;
            {
                let mut c = CLIENT.lock().unwrap();
                c.snapshot = status;
                c.attempts.retain(|k| tickets.iter().any(|t| &t.id == k));
            }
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
            if approved {
                for item in mappings().unwrap_or_default() {
                    let key = serde_json::to_string(&item).unwrap();
                    let retry = {
                        let mut c = CLIENT.lock().unwrap();
                        let busy = c.snapshot["sessions"].as_array().is_some_and(|sessions| {
                            sessions.iter().any(|s| {
                                s["ended"].is_null()
                                    && s["src"] == c.snapshot["id"]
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
                            if let Err(e) = launch(a, item, String::new()).await {
                                CLIENT.lock().unwrap().error = e.to_string();
                            }
                        });
                    }
                }
            }
        } else if now().saturating_sub(last) > 30
            || a.session["expires"].as_u64().unwrap_or(0) <= now()
        {
            close_all();
            let mut c = CLIENT.lock().unwrap();
            c.auth = None;
            c.snapshot = V::Null;
            c.error = "控制服务失联或登录已过期，请重新登录".into();
            break;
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
    if window.label() != crate::CONSOLE {
        return Err("仅限主窗口".into());
    }
    dispatch(app, &op, data).await.map_err(|e| e.to_string())
}
async fn dispatch(app: AppHandle, op: &str, data: V) -> Result<V> {
    match op {
        "status" => {
            let c = CLIENT.lock().unwrap();
            let mut s = if c.snapshot.is_object() {
                c.snapshot.clone()
            } else {
                json!({})
            };
            s["signed"] = json!(c.auth.is_some());
            s["error"] = json!(c.error);
            s["has_pass"] = json!(saved("pass")?.is_some());
            s["root"] = json!(root()?);
            s["saved"] = json!(mappings()?);
            s["local"] = json!(c.active.keys().collect::<Vec<_>>());
            Ok(s)
        }
        "login" => {
            let base = field(&data, "base")?.trim_end_matches('/').to_string();
            let issuer = option_env!("SNV_ISSUER").unwrap_or("https://www.skillto.ai");
            let key = secret("identity")?;
            let mut bytes = [0u8; 32];
            ensure!(key.len() == 64);
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = u8::from_str_radix(&key[i * 2..i * 2 + 2], 16)?;
            }
            let session = login::signin(
                &base,
                issuer,
                &crate::sysinfo::host_identity().0,
                bytes,
                |url| Ok(open::that(url)?),
            )
            .await?;
            let a = Auth { base, session };
            CLIENT.lock().unwrap().auth = Some(a.clone());
            tokio::spawn(poll(app, a));
            Ok(json!({}))
        }
        "pass" => {
            let p = field(&data, "password")?;
            ensure!(
                p.chars().count() >= 12 && p.len() <= 128,
                "口令须至少 12 位"
            );
            store("pass", p)?;
            store("credential-version", &nonce())?;
            close_all();
            Ok(json!({}))
        }
        "temporary" => {
            let pwd = format!("{:08}", rand::random_range(0..100000000));
            let mut c = CLIENT.lock().unwrap();
            c.failed = 0;
            c.temporary = Some((pwd.clone(), now() + 600));
            Ok(json!({"code":pwd}))
        }
        "start" => {
            let r: Request = serde_json::from_value(data["request"].clone())?;
            ensure!(!r.resume);
            launch(auth()?, r, field(&data, "password")?.into()).await
        }
        "forget" => {
            remember(&serde_json::from_value(data)?, true)?;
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
            close_all();
            *CLIENT.lock().unwrap() = Client::default();
            a.call("logout", &data).await
        }
        "balance" | "publish" | "unpublish" | "stop" => auth()?.call(op, &data).await,
        _ => bail!("不支持的操作"),
    }
}
