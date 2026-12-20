use super::*;
use rusqlite::{Connection, params};
use serde_json::Value;
static CHANGE: Mutex<()> = Mutex::new(());
const CAPS: [&str; 5] = ["desktop", "terminal", "files", "upload", "mapping"];
fn db() -> Result<Connection> {
    let c = Connection::open(
        config::path()
            .context("config")?
            .with_file_name("access.sqlite"),
    )?;
    c.busy_timeout(Duration::from_secs(3))?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS credentials(owner TEXT,peer TEXT,id TEXT,meta TEXT,PRIMARY KEY(owner,peer,id)); CREATE TABLE IF NOT EXISTS withdrawn(owner TEXT,id TEXT,PRIMARY KEY(owner,id));")?;
    Ok(c)
}
fn owner(a: &Auth) -> Result<String> {
    Ok(hash(&format!("{}:{}", a.base, field(&a.session, "id")?)))
}
fn vault_key(a: &Auth, d: &str, id: &str) -> Result<String> {
    Ok(format!(
        "access-{}",
        hash(&format!("{}:{d}:{id}", owner(a)?))
    ))
}
pub(super) fn records(a: &Auth, d: &str) -> Result<Vec<V>> {
    let c = db()?;
    let mut st =
        c.prepare("SELECT meta FROM credentials WHERE owner=? AND peer=? ORDER BY rowid DESC")?;
    let rows = st.query_map(params![owner(a)?, d], |r| r.get::<_, String>(0))?;
    rows.map(|v| Ok(serde_json::from_str(&v?)?)).collect()
}
fn insert(a: &Auth, d: &str, g: &V, pwd: &str) -> Result<()> {
    let id = field(g, "id")?;
    store(&vault_key(a, d, id)?, pwd)?;
    db()?.execute(
        "INSERT OR REPLACE INTO credentials VALUES(?,?,?,?)",
        params![owner(a)?, d, id, g.to_string()],
    )?;
    Ok(())
}
fn erase_record(a: &Auth, d: &str, g: &V) -> Result<()> {
    let id = field(g, "id")?;
    let c = db()?;
    let tx = c.unchecked_transaction()?;
    if d.is_empty() {
        tx.execute(
            "INSERT OR IGNORE INTO withdrawn VALUES(?,?)",
            params![owner(a)?, id],
        )?;
        if let Some(slot) = g["legacy"].as_str() {
            erase(&slot_key(a, slot)?)?
        }
    }
    tx.execute(
        "DELETE FROM credentials WHERE owner=? AND peer=? AND id=?",
        params![owner(a)?, d, id],
    )?;
    tx.commit()?;
    erase(&vault_key(a, d, id)?)?;
    Ok(())
}
pub(super) fn init(a: &Auth) -> Result<()> {
    let _lock = CHANGE.lock().unwrap();
    let c = db()?;
    let version: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version == 0 {
        if let Some(path) = c.path().filter(|s| !s.is_empty())
            && c.query_row("SELECT EXISTS(SELECT 1 FROM credentials)", [], |r| {
                r.get::<_, bool>(0)
            })?
        {
            c.execute("VACUUM INTO ?", [format!("{path}.pre-v3-{}", nonce())])?;
        }
        c.pragma_update(None, "user_version", 3)?;
    }
    if scoped(a) { return Ok(()); }
    let old = records(a, "")?;
    for slot in SLOTS {
        if old.iter().any(|g| g["legacy"] == slot) {
            continue;
        }
        if let Some(pass) = saved(&slot_key(a, slot)?)? {
            let caps = CAPS
                .into_iter()
                .filter(|k| credential_allows(slot, if *k == "mapping" { "forward" } else { k }))
                .collect::<Vec<_>>();
            insert(
                a,
                "",
                &json!({"id":format!("v2-{}",&nonce()[..32]),"legacy":slot,"name":if slot.is_empty(){"Full"}else{slot},"caps":caps,"enabled":true,"ports":"1-65535","protocols":["tcp","udp"]}),
                &pass,
            )?;
        }
    }
    Ok(())
}
fn has(g: &V, key: &str, k: &str) -> bool {
    g[key].as_array().is_some_and(|v| v.iter().any(|s| s == k))
}
fn range(s: &str) -> Option<(u16, u16)> {
    let s = s.trim();
    let (l, h) = s.split_once('-').unwrap_or((s, s));
    let (a, b) = (l.parse().ok()?, h.parse().ok()?);
    (a > 0 && a <= b).then_some((a, b))
}
pub(super) fn permits(g: &V, k: &str, svc: Option<(&str, u16)>) -> bool {
    let mapping = matches!(k, "forward" | "reverse");
    if g["enabled"] != true || !has(g, "caps", if mapping { "mapping" } else { k }) {
        return false;
    }
    if let Some((proto, p)) = svc {
        return mapping
            && has(g, "protocols", proto)
            && g["ports"].as_str().is_some_and(|s| {
                s.split(',')
                    .filter_map(range)
                    .any(|(a, b)| a <= p && p <= b)
            });
    }
    true
}
pub(super) fn local(a: &Auth, t: &Ticket) -> Result<String> {
    let r = &t.request;
    if let Some(secret) = &t.owner_secret {
        return Ok(secret.clone());
    }
    let g = records(a, "")?
        .into_iter()
        .find(|g| g["id"] == r.credential)
        .context("口令已撤销")?;
    ensure!(
        permits(
            &g,
            &r.kind,
            t.service.as_ref().map(|s| (s.protocol.as_str(), s.port))
        ),
        "口令未授权该业务或端口"
    );
    saved(&vault_key(a, "", &r.credential)?)?.context("口令不可用")
}
pub(super) fn peer(
    a: &Auth,
    d: &str,
    k: &str,
    svc: Option<(&str, u16)>,
) -> Result<(String, String)> {
    let snapshot = CLIENT.lock().unwrap().snapshot.clone();
    if let Some(g) = owned(&snapshot, d) {
        return Ok((field(&g, "id")?.to_owned(), String::new()));
    }
    for g in records(a, d)? {
        if !valid(&snapshot, d, &g) {
            continue;
        }
        if permits(&g, k, svc) {
            let id = field(&g, "id")?;
            if let Some(pwd) = saved(&vault_key(a, d, id)?)? {
                return Ok((id.into(), pwd));
            }
        }
    }
    if svc.is_some() {
        bail!("没有允许此协议及端口的口令")
    }
    ensure!(snapshot["pairVersion"] != 3, "PASSWORD_REQUIRED");
    ensure!(k != "vibe", "PERMISSION_DENIED");
    let raw = saved(&peer_key(a, d, k)?)?.context("PASSWORD_REQUIRED")?;
    Ok(serde_json::from_str(&raw)?)
}
pub(super) fn is_owner(s: &V, d: &str, key: &str) -> bool {
    owned(s, d).is_some_and(|g| g["id"] == key)
}
fn owned(s: &V, d: &str) -> Option<V> {
    let row = s["ownerLinks"]
        .as_array()?
        .iter()
        .find(|l| l["host"] == d && l["src"] == s["id"])?;
    Some(
        json!({"id":row["credential"],"caps":["desktop","terminal","files","upload","mapping","vibe"],"ports":"1-65535","protocols":["tcp","udp"],"enabled":true,"owner":true}),
    )
}
pub(super) fn owners(s: &mut V) {
    for l in s["ownerLinks"].as_array().cloned().unwrap_or_default() {
        let out = l["src"] == s["id"];
        let peer = &l[if out { "host" } else { "src" }];
        let key = if out { "vibePairs" } else { "vibeInbound" };
        if let Some(list) = s[key].as_array_mut() {
            list.retain(|r| r["device"] != *peer);
            list.push(json!({"device":peer,"credential":l["credential"],"owner":true}));
        }
    }
}
fn valid(s: &V, d: &str, g: &V) -> bool {
    s[if has(&g, "caps", "vibe") {
        "vibePairs"
    } else {
        "pairAccess"
    }]
    .as_array()
    .is_some_and(|v| {
        v.iter()
            .any(|r| r["device"] == d && r["credential"] == g["id"])
    })
}
pub(super) fn available(a: &Auth, d: &str, id: &str) -> Result<bool> {
    let list = records(a, d)?;
    let c = CLIENT.lock().unwrap();
    if let Some(g) = owned(&c.snapshot, d) {
        return Ok(g["id"] == id);
    }
    Ok(list
        .iter()
        .any(|g| g["id"] == id && valid(&c.snapshot, d, g)))
}
pub(super) fn summary(a: &Auth, s: &mut V) -> Result<()> {
    let mut peers = json!({});
    if let Some(list) = s["devices"].as_array() {
        for dev in list {
            let d = field(dev, "id")?;
            if s["id"] == d {
                continue;
            }
            let mut grants = records(a, d)?;
            grants.retain(|g| valid(s, d, g));
            if let Some(g) = owned(s, d) {
                grants = vec![g]
            }
            let mut caps = vec![];
            let mut legacy = false;
            for k in CAPS {
                let kind = if k == "mapping" { "forward" } else { k };
                let cached = s["pairVersion"] != 3 && saved(&peer_key(a, d, kind)?)?.is_some();
                legacy |= cached;
                if grants.iter().any(|g| permits(g, kind, None)) || (k != "mapping" && cached) {
                    caps.push(k)
                }
            }
            if grants.iter().any(|g| permits(g, "vibe", None)) {
                caps.push("vibe");
            }
            peers[d] = json!({"caps":caps,"grants":grants,"legacy":legacy});
        }
    }
    s["access"] = peers;
    s["credentials"] = json!(records(a, "")?);
    Ok(())
}
pub(super) async fn pair(a: &Auth, d: &str, pwd: &str) -> Result<V> {
    ensure!(
        d.len() == 9
            && d.bytes().all(|v| v.is_ascii_digit())
            && !pwd.is_empty()
            && pwd.len() <= 128
    );
    let r = a
        .call("pair", &json!({"target":d}))
        .await
        .context("设备离线、ID 不正确或客户端需要升级")?;
    let id = field(&r, "id")?;
    let mut answers = None;
    for _ in 0..36 {
        tokio::time::sleep(Duration::from_millis(600)).await;
        let v = a.call("pairPoll", &json!({"id":id})).await?;
        match v["phase"].as_u64() {
            Some(1) if answers.is_none() => {
                let (ans, data) = pair::answer(id, pwd, &v["payload"])?;
                a.call("pairStep", &json!({"id":id,"phase":1,"payload":data}))
                    .await?;
                answers = Some(ans);
            }
            Some(3) => {
                let g = answers
                    .context("pair")?
                    .confirm(&v["payload"])
                    .context("口令验证失败")?;
                ensure!(owner(a)? == owner(&auth()?)?);
                insert(a, d, &g, pwd)?;
                for old in records(a, d)? {
                    if old["id"] != g["id"] {
                        erase_record(a, d, &old)?;
                    }
                }
                // The authenticated proof may precede our next directory poll.
                // Seed only this credential; the service still checks every launch.
                let mut c = CLIENT.lock().unwrap();
                if c.auth
                    .as_ref()
                    .is_some_and(|current| current.session["id"] == a.session["id"])
                {
                    for k in ["vibePairs", "pairAccess"] {
                        if let Some(rows) = c.snapshot[k].as_array_mut() {
                            rows.retain(|r| r["device"] != d);
                            if if k == "vibePairs" {
                                has(&g, "caps", "vibe")
                            } else {
                                g["caps"] != json!(["vibe"])
                            } {
                                rows.push(json!({"device":d,"credential":g["id"]}));
                            }
                        }
                    }
                }
                return Ok(g);
            }
            _ => {}
        }
    }
    bail!("设备验证超时")
}
pub(super) async fn poll(
    a: &Auth,
    requests: V,
    pending: &mut HashMap<String, (u64, pair::Challenges)>,
) -> Result<()> {
    pending.retain(|_, (exp, _)| *exp > now());
    let c = db()?;
    let ids = c
        .prepare("SELECT id FROM withdrawn WHERE owner=?")?
        .query_map([owner(a)?], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(c);
    for id in ids {
        a.call("revokeCredential", &json!({"credential":id}))
            .await?;
        db()?.execute(
            "DELETE FROM withdrawn WHERE owner=? AND id=?",
            params![owner(a)?, id],
        )?;
    }
    for q in requests.as_array().into_iter().flatten() {
        let id = field(q, "id")?;
        let payload = if q["phase"] == 0 {
            if pending.contains_key(id) {
                continue;
            }
            let mut slots = vec![];
            for mut g in records(a, "")? {
                if g["enabled"] != true {
                    continue;
                }
                if has(&g, "caps", "vibe") {
                    if CLIENT.lock().unwrap().snapshot["pairVersion"] != 3 {
                        continue;
                    }
                    g.as_object_mut().unwrap().remove("vibe");
                    g["recipient"] = q["src"].clone();
                }
                let key = vault_key(a, "", field(&g, "id")?)?;
                if let Some(pwd) = saved(&key)? {
                    g.as_object_mut().unwrap().remove("legacy");
                    g.as_object_mut().unwrap().remove("name");
                    slots.push((pwd, g))
                }
            }
            let (states, msg) = pair::challenge(id, slots)?;
            pending.insert(id.into(), (now() + 32, states));
            msg
        } else {
            let Some((_, state)) = pending.remove(id) else {
                continue;
            };
            let result = state.finish(&q["payload"]).unwrap_or(V::Null);
            if records(a, "")?
                .iter()
                .any(|g| g["id"] == result["grant"]["id"] && g["enabled"] == true)
            {
                result
            } else {
                V::Null
            }
        };
        a.call(
            "pairStep",
            &json!({"id":id,"phase":q["phase"],"payload":payload}),
        )
        .await?;
    }
    Ok(())
}
pub(super) fn random() -> String {
    use rand::Rng;
    let chars = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    (0..12)
        .map(|_| chars[rand::rng().random_range(0..chars.len())] as char)
        .collect()
}
fn edit(a: &Auth, v: &V, remove: bool) -> Result<Vec<String>> {
    let _guard = CHANGE.lock().unwrap();
    let list = records(a, "")?;
    let old = list.iter().find(|g| g["id"] == v["id"]);
    ensure!(
        old.is_some() || (!remove && v["id"].is_null() && list.len() < 32),
        "口令不存在或已达32条"
    );
    if !remove {
        let name = field(v, "name")?.trim();
        ensure!(!name.is_empty() && name.chars().count() <= 40);
        let caps = v["caps"].as_array().context("权限")?;
        let vibe = has(v, "caps", "vibe");
        ensure!(
            !caps.is_empty()
                && caps
                    .iter()
                    .all(|s| s == "vibe" || CAPS.iter().any(|k| s == k))
        );
        if has(v, "caps", "mapping") {
            let ports = field(v, "ports")?;
            ensure!(
                ports.len() <= 256 && ports.split(',').all(|p| range(p).is_some()),
                "端口范围无效"
            );
            ensure!(
                has(v, "protocols", "tcp") || has(v, "protocols", "udp"),
                "请选择协议"
            )
        }
        let pass = match field(v, "password") {
            Ok(p) => p.to_owned(),
            Err(_) => saved(&vault_key(a, "", field(old.context("请输入口令")?, "id")?)?)?
                .context("请输入口令")?,
        };
        ensure!(
            pass.chars().count() >= 12 && pass.len() <= 128,
            "口令至少12位"
        );
        for g in &list {
            if g["id"] != v["id"] {
                ensure!(
                    saved(&vault_key(a, "", field(g, "id")?)?)?.as_deref() != Some(&pass),
                    "口令重复"
                )
            }
        }
        let mut g = json!({"id":format!("v2-{}",&nonce()[..32]),"name":name,"caps":caps,"enabled":v["enabled"]!=false,"ports":v["ports"],"protocols":v["protocols"]});
        if vibe {
            g["vibe"] = v["vibe"].clone();
            g["vibe"]["id"] = g["id"].clone();
        }
        insert(a, "", &g, &pass)?;
    }
    let mut changed = vec![];
    if let Some(g) = old {
        erase_record(a, "", g)?;
        changed.push(field(g, "id")?.to_string());
        if let Some(slot) = g["legacy"].as_str() {
            changed.push(slot.into());
        }
    }
    Ok(changed)
}
pub(super) async fn dispatch(op: &str, v: V) -> Result<Value> {
    let a = auth()?;
    match op {
        "pair" => return pair(&a, field(&v, "target")?, field(&v, "password")?).await,
        "generate" => return Ok(json!(random())),
        "edit" | "delete" => {
            let mut v = v;
            if op == "edit" && has(&v, "caps", "vibe") {
                v["vibe"] = vibe_client::scope(&v["vibe"]).await?;
                ensure!(owner(&auth()?)? == owner(&a)?, "AUTH_CHANGED");
            }
            let changed = edit(&a, &v, op == "delete")?;
            for id in &changed {
                vibe_client::revoke(id)?;
            }
            let ids = {
                let mut c = CLIENT.lock().unwrap();
                let ids = c
                    .inbound
                    .iter()
                    .filter(|(_, k)| changed.contains(k))
                    .map(|(id, _)| id.clone())
                    .collect::<Vec<_>>();
                for id in &ids {
                    if let Some(h) = c.active.remove(id) {
                        h.abort()
                    }
                    c.inbound.remove(id);
                }
                ids
            };
            for id in ids {
                let _ = a.call("stop", &json!({"id":id})).await;
            }
        }
        "copy" | "reveal" => {
            let id = field(&v, "id")?;
            ensure!(records(&a, "")?.iter().any(|g| g["id"] == id));
            let pass = saved(&vault_key(&a, "", id)?)?.context("missing")?;
            let device = field(&a.session, "id")?.to_owned();
            let copy = op == "copy";
            tokio::task::spawn_blocking(move || super::disclose::show(&pass, &device, copy))
                .await??;
        }
        "forget" | "remove" => {
            let d = field(&v, "target")?;
            ensure!(d.len() == 9);
            if op == "remove" {
                a.call("removeSharedDevice", &json!({"target":d})).await?;
            }
            let _guard = CHANGE.lock().unwrap();
            for g in records(&a, d)? {
                if op == "remove" || g["id"] == v["id"] {
                    if has(&g, "caps", "vibe") {
                        vibe_client::forget(field(&g, "id")?)?;
                    }
                    erase_record(&a, d, &g)?
                }
            }
            for k in ["desktop", "terminal", "files", "forward"] {
                let key = peer_key(&a, d, k)?;
                if op == "remove"
                    || v["id"].is_null()
                    || saved(&key)?.is_some_and(|s| {
                        serde_json::from_str::<V>(&s).is_ok_and(|s| s[0] == v["id"])
                    })
                {
                    erase(&key)?
                }
            }
            for r in mappings(&a)? {
                if r.target == d && (op == "remove" || v["id"].is_null() || v["id"] == r.credential)
                {
                    remember(&a, &r, true)?
                }
            }
        }
        _ => bail!("unknown operation"),
    }
    Ok(json!({}))
}

#[test]
fn scoped_credentials_isolate_business_and_ports() {
    let g = json!({"caps":["mapping","terminal"],"enabled":true,"ports":"80,8000-8100","protocols":["tcp"]});
    assert!(permits(&g, "terminal", None));
    assert!(!permits(&g, "desktop", None));
    assert!(!permits(&g, "upload", None));
    assert!(permits(&g, "reverse", Some(("tcp", 8080))));
    assert!(!permits(&g, "reverse", Some(("udp", 8080))));
    assert!(!permits(&g, "forward", Some(("tcp", 8101))));
    assert_eq!(random().len(), 12);
}

#[test]
fn vibe_never_inherits_legacy_pairing() {
    let g = json!({"id":"grant","caps":["vibe"],"enabled":true});
    let old =
        json!({"devices":[{"id":"d","mine":1}],"pairAccess":[{"device":"d","credential":"grant"}]});
    assert!(!valid(&old, "d", &g));
    assert!(permits(&g, "vibe", None));
    for k in [
        "desktop", "terminal", "files", "upload", "forward", "reverse",
    ] {
        assert!(!permits(&g, k, None));
    }
    let s = json!({"vibePairs":[{"device":"d","credential":"grant"}]});
    assert!(valid(&s, "d", &g));
    assert!(!valid(&s, "other", &g));
    assert!(!valid(&s, "d", &json!({"id":"grant","caps":["desktop"]})));
}
#[test]
fn ownership_alone_does_not_keep_revoked_credentials() {
    let mut s =
        json!({"devices":[{"id":"a","mine":1}],"pairAccess":[{"device":"a","credential":"yes"}]});
    assert!(valid(&s, "a", &json!({"id":"yes"})));
    assert!(!valid(&s, "a", &json!({"id":"no"})));
    s["pairAccess"] = json!([]);
    assert!(!valid(&s, "a", &json!({"id":"yes"})));
}

#[test]
fn account_links_are_directional_and_mixed_grants_replace() {
    let mut s = json!({"id":"a","ownerLinks":[{"src":"a","host":"b","credential":"ab"},{"src":"b","host":"a","credential":"ba"}],"vibePairs":[],"vibeInbound":[]});
    owners(&mut s);
    assert!(is_owner(&s, "b", "ab"));
    assert!(!is_owner(&s, "b", "ba"));
    assert!(!is_owner(&s, "c", "ab"));
    for k in [
        "desktop", "terminal", "files", "upload", "forward", "reverse", "vibe",
    ] {
        assert!(permits(&owned(&s, "b").unwrap(), k, None));
    }
    assert_eq!(s["vibeInbound"][0]["credential"], "ba");
    let mixed = json!({"id":"other","enabled":true,"caps":["files","vibe"]});
    assert!(permits(&mixed, "files", None));
    assert!(!permits(&mixed, "upload", None));
    assert!(permits(&mixed, "vibe", None));
    assert!(!valid(&s, "b", &mixed));
}
