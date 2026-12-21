pub(super) mod media;
use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use tauri::Emitter;
use tokio::sync::oneshot;
pub(crate) mod happy;
mod ipc;
mod local_catalog;
use ops::handle;
mod ops;
#[derive(Clone)]
struct Ctx {
    app: AppHandle,
    profile: String,
    owner: String,
    account: String,
}
fn binding_name(profile: &str) -> Result<String> {
    if profile == "happy" {
        Ok(format!("mcp-happy-{}", account()?))
    } else {
        Ok(format!("mcp-{profile}"))
    }
}
fn profile(v: &V) -> Result<&str> {
    let p = field(v, "profile")?;
    ensure!(
        matches!(
            p,
            "codex" | "claude" | "cursor" | "workbuddy" | "custom" | "happy"
        ),
        "INVALID_CLIENT"
    );
    Ok(p)
}
fn account() -> Result<String> {
    let a = auth()?;
    Ok(hash(&format!("{}:{}", a.base, field(&a.session, "id")?)))
}
fn db() -> Result<Connection> {
    let path = config::path()
        .context("config")?
        .with_file_name("automation.sqlite");
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(2))?;
    Ok(db)
}
fn init() -> Result<()> {
    db()?.execute_batch("CREATE TABLE IF NOT EXISTS items(account TEXT,profile TEXT,kind TEXT,id TEXT,body TEXT NOT NULL,PRIMARY KEY(account,profile,kind,id));
 CREATE TABLE IF NOT EXISTS audit(at INTEGER,account TEXT,profile TEXT,tool TEXT,device TEXT,result TEXT,request_id TEXT);
 CREATE TABLE IF NOT EXISTS happy_rpc_ms(at INTEGER,operation TEXT,wait_ms INTEGER,service_ms INTEGER);
 DELETE FROM happy_rpc_ms WHERE at<unixepoch()-86400;
 CREATE TABLE IF NOT EXISTS mutations(account TEXT,profile TEXT,id TEXT,at INTEGER,PRIMARY KEY(account,profile,id));
 CREATE TABLE IF NOT EXISTS settings(id TEXT PRIMARY KEY,val INTEGER);
 INSERT OR IGNORE INTO settings(id,val) VALUES('enabled',1);
 DELETE FROM mutations WHERE at<unixepoch()-86400;
 DELETE FROM audit WHERE at<unixepoch()-2592000;")?;
    Ok(())
}
fn enabled() -> bool {
    db().and_then(|c| {
        Ok(
            c.query_row("SELECT val FROM settings WHERE id='enabled'", [], |r| {
                r.get::<_, bool>(0)
            })?,
        )
    })
    .unwrap_or(false)
}
fn audit(x: &Ctx, t: &str, a: &V, id: &str, r: &V) -> Result<()> {
    let d = a["deviceId"]
        .as_str()
        .or(a["granteeDeviceId"].as_str())
        .unwrap_or("");
    let safe = if d.len() == 9 && d.bytes().all(|b| b.is_ascii_digit()) {
        d
    } else {
        ""
    };
    db()?.execute(
        "INSERT INTO audit VALUES(unixepoch(),?,?,?,?,?,?)",
        params![
            x.account,
            x.profile,
            t,
            safe,
            r["error"]["code"].as_str().unwrap_or("OK"),
            hash(id)
        ],
    )?;
    Ok(())
}
fn list(x: &Ctx, k: &str) -> Result<Vec<V>> {
    let db = db()?;
    let mut st = db.prepare("SELECT body FROM items WHERE account=? AND profile=? AND kind=?")?;
    let it = st.query_map(params![x.account, x.profile, k], |r| r.get::<_, String>(0))?;
    it.map(|v| Ok(serde_json::from_str(&v?)?)).collect()
}
fn get(x: &Ctx, k: &str, id: &str) -> Result<V> {
    let s: Option<String> = db()?
        .query_row(
            "SELECT body FROM items WHERE account=? AND profile=? AND kind=? AND id=?",
            params![x.account, x.profile, k, id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(serde_json::from_str(&s.context("NOT_FOUND")?)?)
}
fn save(x: &Ctx, k: &str, id: &str, v: &V) -> Result<()> {
    db()?.execute(
        "INSERT OR REPLACE INTO items VALUES(?,?,?,?,?)",
        params![x.account, x.profile, k, id, v.to_string()],
    )?;
    Ok(())
}
fn remove(x: &Ctx, k: &str, id: &str) -> Result<()> {
    db()?.execute(
        "DELETE FROM items WHERE account=? AND profile=? AND kind=? AND id=?",
        params![x.account, x.profile, k, id],
    )?;
    Ok(())
}
fn has(v: &V, key: &str, val: &str) -> bool {
    v[key]
        .as_array()
        .is_some_and(|a| a.iter().any(|i| i == val))
}
fn port_ok(s: &str, port: u16) -> bool {
    port > 0 && s.split(',').any(|pair| {
        let pair = pair.trim();
        let (a, b) = pair.split_once('-').unwrap_or((pair, pair));
        matches!((a.parse::<u16>(),b.parse::<u16>()),(Ok(lo),Ok(hi)) if lo>0&&lo<=port&&port<=hi)
    })
}
// Server ownership is authoritative. Never cache implicit access as an explicit grant.
fn effective(mut grants: Vec<V>, snapshot: &V) -> Vec<V> {
    if let Some(peers) = snapshot["devices"].as_array() {
        for peer in peers {
            let Some(d) = peer["id"].as_str() else {
                continue;
            };
            if !matches!(peer["mine"].as_i64(), Some(0 | 1))
                || peer["vibe_only"] == 1
                || d == snapshot["id"]
                || grants.iter().any(|g| g["deviceId"] == d)
            {
                continue;
            }
            grants.push(json!({"deviceId":d,"implicit":true,"revision":"visible-v1","route":"direct","routes":["direct","relay"],
                "caps":["screen","input","clipboard.read","clipboard.write","terminal","exec","files.read","files.write","delete","forward","reverse","persistent","publish"],
                "protocols":["tcp","udp"],"ports":"1-65535","entries":"1-65535"}));
        }
    }
    grants.retain(|g| {
        g["disabled"] != true
            && snapshot["devices"].as_array().is_some_and(|peers| {
                peers.iter().any(|peer| {
                    peer["id"] == g["deviceId"]
                        && peer["id"] != snapshot["id"]
                        && peer["vibe_only"] != 1
                        && matches!(peer["mine"].as_i64(), Some(0 | 1))
                })
            })
    });
    grants
}
#[test]
fn vibe_only_never_gets_automation_permissions() {
    let s = json!({"id":"a","devices":[{"id":"b","mine":0,"vibe_only":1}]});
    assert!(effective(vec![], &s).is_empty());
    assert!(effective(vec![json!({"deviceId":"b","caps":["exec"]})], &s).is_empty());
}
fn grants(x: &Ctx) -> Result<Vec<V>> {
    if x.profile == "happy" {
        return Ok(Vec::new());
    }
    ensure!(x.account == account()?, "LOGIN_REQUIRED");
    Ok(effective(
        list(x, "grant")?,
        &CLIENT.lock().unwrap().snapshot,
    ))
}
#[test]
fn owned_and_shared_defaults() {
    let mut devices = json!({"id":"1","devices":[{"id":"1","mine":1},{"id":"2","mine":1},{"id":"3","mine":0},{"id":"4"}]});
    let grants = effective(vec![], &devices);
    assert_eq!(grants.len(), 2);
    for (i, id) in ["2", "3"].iter().enumerate() {
        assert_eq!(grants[i]["deviceId"], *id);
        assert_eq!(grants[i]["caps"].as_array().unwrap().len(), 13);
        assert_eq!(grants[i]["ports"], "1-65535");
        let disabled = effective(vec![json!({"deviceId":id,"disabled":true})], &devices);
        assert_eq!(disabled.len(), 1);
        assert_ne!(disabled[0]["deviceId"], *id);
    }
    let limited = json!({"deviceId":"3","caps":["screen"]});
    assert_eq!(effective(vec![limited.clone()], &devices)[0], limited);
    devices["devices"].as_array_mut().unwrap().remove(2);
    assert_eq!(effective(vec![limited], &devices), vec![grants[0].clone()]);
    assert!(effective(vec![], &V::Null).is_empty());
}
fn allowed(x: &Ctx, d: &str, cap: &str) -> Result<V> {
    ensure!(enabled(), "MCP_DISABLED");
    ensure!(account()? == x.account, "LOGIN_REQUIRED");
    let g = grants(x)?
        .into_iter()
        .find(|g| g["deviceId"] == d)
        .context("DEVICE_PERMISSION_REQUIRED")?;
    ensure!(
        cap.is_empty() || has(&g, "caps", cap),
        "DEVICE_PERMISSION_REQUIRED"
    );
    let c = CLIENT.lock().unwrap();
    ensure!(
        !c.offline
            && c.snapshot["enabled"] == true
            && c.snapshot["id"] != d
            && c.snapshot["devices"]
                .as_array()
                .is_some_and(|a| a.iter().any(|i| i["id"] == d)),
        "DEVICE_UNAVAILABLE"
    );
    Ok(g)
}
fn panel(app: &AppHandle) {
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        crate::open_console(&a);
        let _ = a.emit_to(crate::CONSOLE, "snv-panel", ());
    });
}
pub(super) async fn ui(app: &AppHandle, op: &str, v: V) -> Result<V> {
    if op == "ai.result" {
        if let Some(sender) = PENDING.lock().unwrap().remove(field(&v, "id")?) {
            let _ = sender.send(v["value"].clone());
        }
        return Ok(V::Null);
    }
    let p = profile(&v)?;
    ensure!(
        p != "happy" || matches!(op, "ai.list" | "ai.enable" | "ai.bind" | "ai.launchHappy"),
        "PERMISSION_DENIED"
    );
    let x = Ctx {
        profile: p.into(),
        owner: String::new(),
        account: account()?,
        app: app.clone(),
    };
    match op {
        "ai.launchHappy" if p == "happy" => {
            return tokio::task::spawn_blocking(happy::launch).await?;
        }
        "ai.skill" => return Ok(json!({"path":install_skill(p)?})),
        "ai.list" => {
            let c = db()?;
            let mut st=c.prepare("SELECT at,tool,device,result FROM audit WHERE account=? AND profile=? ORDER BY rowid DESC LIMIT 30")?;
            let log=st.query_map(params![x.account,x.profile],|r|Ok(json!({"at":r.get::<_,i64>(0)?,"tool":r.get::<_,String>(1)?,"device":r.get::<_,String>(2)?,"result":r.get::<_,String>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut live = Vec::new();
            for (id, s) in LIVE.lock().unwrap().iter() {
                if s.x.profile == p && s.x.account == x.account {
                    live.push(json!({"id":id,"device":s.device,"kind":s.kind}))
                }
            }
            return Ok(
                json!({"enabled":enabled(),"grants":grants(&x)?,"bound":saved(&binding_name(p)?)?.is_some(),"log":log,"live":live,"rules":list(&x,"mapping")?,"tasks":ops::tasks(&x)}),
            );
        }
        "ai.enable" => {
            let on = v["enabled"].as_bool().context("switch")?;
            db()?.execute("INSERT OR REPLACE INTO settings VALUES('enabled',?)", [on])?;
            if !on {
                happy::clear();
                stop_where(|_| true).await;
                ops::cancel_all(None);
            }
        }
        "ai.bind" => {
            let raw = nonce();
            store(&binding_name(p)?, &hash(&raw))?;
            stop_where(|s| s.x.profile == p).await;
            let exe = std::env::current_exe()?.with_file_name(if cfg!(windows) {
                "snv-mcp.exe"
            } else {
                "snv-mcp"
            });
            return Ok(
                json!({"command":exe,"args":["--stdio","--profile",p],"env":{"SNV_BINDING":raw}}),
            );
        }
        "ai.grant" | "ai.revoke" => {
            let d = field(&v, "deviceId")?;
            ensure!(d.len() == 9 && d.bytes().all(|b| b.is_ascii_digit()));
            if op == "ai.grant" {
                let s = CLIENT.lock().unwrap().snapshot.clone();
                ensure!(
                    s["id"] != d
                        && s["devices"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|i| i["id"] == d))
                );
                ensure!(has(&v, "routes", field(&v, "route")?));
            }
            {
                save(&x, "grant", d, &json!({"deviceId":d,"disabled":true}))?;
                stop_where(|s| s.x.profile == p && s.x.account == x.account && s.device == d).await;
                ops::cancel_all(Some((&x, d)));
                for r in list(&x, "mapping")? {
                    if r["deviceId"] == d {
                        remove(&x, "mapping", field(&r, "mappingId")?)?;
                    }
                }
                for svc in list(&x, "publication")? {
                    if svc["deviceId"] == d {
                        save(&x, "withdraw", field(&svc, "id")?, &svc)?;
                    }
                }
            }
            if op == "ai.grant" {
                let mut grant = v.clone();
                grant["revision"] = json!(nonce());
                save(&x, "grant", d, &grant)?;
            }
        }
        "ai.takeover" => {
            let id = field(&v, "id")?;
            stop_where(|s| s.id == id).await;
        }
        "ai.forget" => {
            remove(&x, "mapping", field(&v, "id")?)?;
            stop_where(|s| s.rule == v["id"] && s.x.profile == p).await;
        }
        _ => bail!("INVALID_ARGUMENT"),
    }
    Ok(json!({"ok":true}))
}
type Replies = HashMap<String, oneshot::Sender<V>>;
static PENDING: LazyLock<Mutex<Replies>> = LazyLock::new(Default::default);
async fn web(x: &Ctx, op: &str, sid: &str, args: &V) -> Result<V> {
    let id = nonce();
    let (tx, rx) = oneshot::channel();
    PENDING.lock().unwrap().insert(id.clone(), tx);
    let sent = x.app.emit_to(
        crate::CONSOLE,
        "snv-action",
        json!({"id":id,"sessionId":sid,"op":op,"args":args}),
    );
    let result = tokio::time::timeout(Duration::from_secs(35), rx).await;
    PENDING.lock().unwrap().remove(&id);
    sent?;
    let v = result.context("OUTCOME_UNKNOWN")??;
    if let Some(e) = v["failure"].as_str() {
        bail!("{}", e)
    }
    Ok(v)
}
#[derive(Clone)]
struct Live {
    x: Ctx,
    id: String,
    device: String,
    kind: String,
    route: String,
    rule: String,
    persistent: bool,
    revision: V,
    features: bool,
    lease: u64,
}
static LIVE: LazyLock<Mutex<HashMap<String, Live>>> = LazyLock::new(Default::default);
async fn stop_where(f: impl Fn(&Live) -> bool) {
    let items = {
        let mut l = LIVE.lock().unwrap();
        let ids = l
            .iter()
            .filter(|(_, s)| f(s))
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>();
        ids.iter().filter_map(|i| l.remove(i)).collect::<Vec<_>>()
    };
    for s in items {
        ops::cancel_session(&s.id);
        {
            let mut c = CLIENT.lock().unwrap();
            c.media.remove(&s.id);
            c.files.remove(&s.id);
            if let Some(job) = c.active.remove(&s.id) {
                job.abort();
            }
        }
        if let Ok(a) = auth() {
            let _ = a.call("stop", &json!({"id":s.id})).await;
        }
        let _ = s.x.app.emit_to(crate::CONSOLE, "snv-closed", s.id);
    }
}
async fn disconnect(owner: &str) {
    stop_where(|s| s.x.owner == owner && !s.persistent).await;
}
pub(crate) fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        if init().is_err() {
            return;
        }
        let _ = dispatch(app.clone(), "status", json!({})).await;
        tokio::spawn(ops::maintain(app.clone()));
        if ipc::listen(app).await.is_err() {
            tracing::warn!("AI IPC unavailable");
        }
    });
}

fn install_skill(profile: &str) -> Result<std::path::PathBuf> {
    use std::fs;
    let home = dirs::home_dir().context("HOME_UNAVAILABLE")?;
    let base = match profile {
        "codex" => home.join(".agents/skills"),
        "claude" => home.join(".claude/skills"),
        "cursor" => home.join(".cursor/skills"),
        _ => dirs::download_dir().unwrap_or(home).join("snv-skill-2.4.0"),
    };
    let dest = base.join("skillto-n-vibe");
    let files = [
        (
            "SKILL.md",
            include_bytes!("../../../../../../skills/skillto-n-vibe/SKILL.md").as_slice(),
        ),
        (
            "references/tools.md",
            include_bytes!("../../../../../../skills/skillto-n-vibe/references/tools.md")
                .as_slice(),
        ),
        (
            "agents/openai.yaml",
            include_bytes!("../../../../../../skills/skillto-n-vibe/agents/openai.yaml").as_slice(),
        ),
    ];
    if dest.try_exists()? {
        ensure!(
            files
                .iter()
                .all(|(p, b)| fs::read(dest.join(p)).is_ok_and(|v| v == *b)),
            "SKILL_CONFLICT"
        );
        return Ok(dest);
    }
    fs::create_dir_all(&base)?;
    fs::create_dir(&dest)?;
    for (path, bytes) in files {
        let file = dest.join(path);
        fs::create_dir_all(file.parent().unwrap())?;
        std::io::Write::write_all(&mut fs::File::create_new(file)?, bytes)?;
    }
    Ok(dest)
}
