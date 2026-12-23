mod membership;
mod pairing;
mod relay;
#[cfg(test)]
mod vibe_tests;
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::{get, post},
};
use network::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value as V, json};
use std::{
    collections::HashMap,
    env,
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

type Shared = Arc<Mutex<Db>>;

#[derive(Debug)]
enum RegistrationDenial {
    ChallengeExpired,
    BoundToOtherAccount,
    LoginDisabled,
}

impl std::fmt::Display for RegistrationDenial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::ChallengeExpired => "device_challenge_expired",
            Self::BoundToOtherAccount => "device_bound_to_other_account",
            Self::LoginDisabled => "device_login_disabled",
        })
    }
}

impl std::error::Error for RegistrationDenial {}

#[derive(Clone)]
struct Login {
    sub: String,
    device: String,
    expires: u64,
}
struct Live {
    punch: Option<relay::PunchWindow>,
    a: Ticket,
    b: Ticket,
    started: bool,
    stop: watch::Sender<bool>,
    until: u64,
    allocation: Option<membership::Usage>,
}
struct Db {
    sql: Connection,
    admin: String,
    cert: String,
    addr: String,
    auth: HashMap<String, Login>,
    challenges: HashMap<String, u64>,
    live: HashMap<String, Live>,
    pairs: HashMap<String, pairing::Pair>,
    ready: HashMap<String, bool>,
}
fn field<'a>(v: &'a V, k: &str) -> Result<&'a str> {
    let s = v[k].as_str().context("missing field")?;
    ensure!(!s.trim().is_empty() && s.len() <= 512, "invalid field");
    Ok(s)
}
fn num(v: &V, k: &str) -> Result<u64> {
    v[k].as_u64()
        .filter(|&n| n <= i64::MAX as u64)
        .context("invalid integer")
}
fn audit(db: &Connection, user: &str, event: &str, id: &str) -> Result<()> {
    db.execute(
        "INSERT INTO audit(actor,event,object) VALUES(?,?,?)",
        (user, event, id),
    )?;
    Ok(())
}
fn rows(c: &Connection, q: &str, args: impl rusqlite::Params) -> Result<V> {
    let mut st = c.prepare(q)?;
    let names = st
        .column_names()
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
    let list = st
        .query_map(args, |row| {
            let mut obj = json!({});
            for (i, name) in names.iter().enumerate() {
                obj[name] = match row.get_ref(i)? {
                    rusqlite::types::ValueRef::Integer(i) => json!(i),
                    rusqlite::types::ValueRef::Text(s) => json!(String::from_utf8_lossy(s)),
                    _ => V::Null,
                };
            }
            Ok(obj)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(V::Array(list))
}
impl Db {
    fn new(sql: Connection, admin: String, cert: String, addr: String) -> Result<Self> {
        let version: i64 = sql.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!((0..=9).contains(&version), "unsupported database version");
        if version == 0 {
            sql.execute_batch(include_str!("../../../migrations/001.sql"))?;
        }
        if version < 2 {
            sql.execute_batch(include_str!("../../../migrations/002.sql"))?;
        }
        if version < 3 {
            sql.execute_batch(include_str!("../../../migrations/003.sql"))?;
        }
        if version < 4 {
            sql.execute_batch(include_str!("../../../migrations/004.sql"))?;
        }
        if version < 5 {
            sql.execute_batch(include_str!("../../../migrations/005.sql"))?;
        }
        if version < 6 {
            sql.execute_batch(include_str!("../../../migrations/006.sql"))?;
        }
        if version < 7 {
            sql.execute_batch(include_str!("../../../migrations/007.sql"))?;
        }
        if version < 8 {
            sql.execute_batch(include_str!("../../../migrations/008.sql"))?;
        }
        if version < 9 {
            if version > 0
                && let Some(path) = sql.path().filter(|p| !p.is_empty())
            {
                sql.execute("VACUUM INTO ?", [format!("{path}.pre-v9-{}", nonce())])?;
            }
            sql.execute_batch(include_str!("../../../migrations/009.sql"))?;
        }
        sql.execute("DELETE FROM device_logins WHERE expires<=unixepoch()", [])?;
        let auth = sql.prepare("SELECT digest,device,l.sub,expires FROM device_logins l JOIN devices d ON d.id=l.device AND d.sub=l.sub JOIN users u ON u.sub=l.sub WHERE NOT EXISTS(SELECT 1 FROM login_denials WHERE (scope='user' AND subject=l.sub) OR (scope='device' AND subject=l.device))")?
            .query_map([], |r| Ok((r.get(0)?, Login {device:r.get(1)?,sub:r.get(2)?,expires:r.get::<_,i64>(3)? as u64})))?
            .collect::<rusqlite::Result<HashMap<_,_>>>()?;
        sql.execute(
            "UPDATE sessions SET ended=unixepoch(),reason='restart' WHERE ended IS NULL",
            [],
        )?;
        Ok(Self {
            sql,
            admin,
            cert,
            addr,
            auth,
            challenges: HashMap::new(),
            live: HashMap::new(),
            pairs: HashMap::new(),
            ready: HashMap::new(),
        })
    }
    fn policy(&self, id: &str) -> Result<(String, u32)> {
        Ok(self.sql.query_row("SELECT u.sub,u.policy & d.policy FROM devices d JOIN users u USING(sub) WHERE d.id=? AND u.enabled=1 AND d.enabled=1",[id],|r|Ok((r.get(0)?,r.get(1)?)))?)
    }
    fn owner_policy(&self, id: &str) -> Result<u32> {
        let (sub, p) = self.policy(id)?;
        if self.sql.query_row(
            "SELECT EXISTS(SELECT 1 FROM audit WHERE actor=? AND event='vibePolicy')",
            [id],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(p);
        }
        let mut bits = VIBE_HOST | VIBE_USE;
        for (scope, key) in [("device", id), ("user", sub.as_str())] {
            bits &= self
                .sql
                .query_row(
                    "SELECT mask FROM vibe_ceiling WHERE scope=? AND subject=?",
                    params![scope, key],
                    |r| r.get::<_, u32>(0),
                )
                .optional()?
                .unwrap_or(bits);
        }
        Ok(p | bits)
    }
    fn owner_link(&self, src: &str, r: &Request) -> Result<bool> {
        Ok(self.sql.query_row("SELECT EXISTS(SELECT 1 FROM owner_links l JOIN devices a ON a.id=l.src AND a.sub=l.sub JOIN devices b ON b.id=l.host AND b.sub=l.sub WHERE l.host=? AND l.src=? AND l.credential=? AND a.pair_version>=3 AND b.pair_version>=3)",params![r.target,src,r.credential],|r|r.get(0))?)
    }
    fn validate(&self, src: &str, r: &Request) -> Result<Option<Service>> {
        ensure!(src != r.target);
        let (sub, a) = self.policy(src)?;
        membership::allows(&self.sql, &sub, &r.route)?;
        let (target_sub, b) = self.policy(&r.target)?;
        if self.owner_link(src, r)? {
            r.check(self.owner_policy(src)?, self.owner_policy(&r.target)?)?;
        } else {
            r.check(a, b)?;
        }
        if r.credential.starts_with("v2-") {
            ensure!((target_sub==sub && self.owner_link(src,r)?) || self.sql.query_row("SELECT EXISTS(SELECT 1 FROM vibe_pairs WHERE host=? AND src=? AND recipient=? AND credential=? AND CASE WHEN ?='vibe' THEN vibe ELSE standard END)",params![r.target,src,sub,r.credential,r.kind],|row|row.get::<_,bool>(0))?,"re-pair required");
        } else if !r.temporary {
            ensure!(
                !self.sql.query_row(
                    "SELECT EXISTS(SELECT 1 FROM vibe_pairs WHERE host=? AND src=?)",
                    params![r.target, src],
                    |r| r.get::<_, bool>(0)
                )?,
                "re-pair required"
            );
        }
        if let Some(s) = inline_service(src, r)? {
            ensure!(r.credential.starts_with("v2-"), "pair required");
            return Ok(Some(s));
        }
        if let Some(id) = &r.service {
            let (owner, grantee) = if r.kind == "forward" {
                (r.target.as_str(), src)
            } else {
                (src, r.target.as_str())
            };
            let s=self.sql.query_row("SELECT protocol,port,name FROM services WHERE id=? AND owner=? AND grantee=? AND active=1",(id,owner,grantee),|row|Ok(Service{id:id.clone(),owner:owner.into(),grantee:grantee.into(),protocol:row.get(0)?,port:row.get(1)?,name:row.get(2)?}))?;
            Ok(Some(s))
        } else {
            Ok(None)
        }
    }
    fn stop(&mut self, id: &str, reason: &str) -> Result<()> {
        self.ready.remove(id);
        if let Some(l) = self.live.remove(id) {
            l.stop.send_replace(true);
            self.sql.execute(
                "UPDATE sessions SET ended=unixepoch(),reason=? WHERE id=?",
                (reason, id),
            )?;
            if let Some(a) = l.allocation {
                a.finish(&mut self.sql, id)?;
            }
        }
        Ok(())
    }
    fn sweep(&mut self) -> Result<()> {
        let ts = now();
        self.pairs.retain(|_, p| p.until > ts);
        self.challenges.retain(|_, v| *v > ts);
        self.auth.retain(|_, v| v.expires > ts);
        let ids = self
            .live
            .iter()
            .filter(|(_, l)| {
                l.until <= ts
                    || self.validate(&l.a.src, &l.a.request).is_err()
                    || [&l.a.src, &l.a.request.target]
                        .iter()
                        .any(|id| !self.auth.values().any(|u| &u.device == *id))
            })
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>();
        for id in ids {
            self.stop(&id, "policy/expiry")?;
        }
        Ok(())
    }
    fn register(&mut self, sub: &str, name: &str, v: &V) -> Result<V> {
        let key = field(v, "key")?;
        let challenge = field(v, "challenge")?;
        if self.challenges.remove(challenge).unwrap_or(0) <= now() {
            return Err(RegistrationDenial::ChallengeExpired.into());
        }
        verify(key, challenge, field(v, "signature")?)?;
        let dev = field(v, "name")?;
        let tx = self.sql.transaction()?;
        membership::register(&tx, sub, name)?;
        // Upgrade only when the signed legacy key belongs to a different subject.
        // Never switch identities on a policy denial or a failed challenge.
        let use_account = v.get("account_identity").is_some() && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM devices WHERE public_key=? AND sub<>?)",
            (key, sub), |row| row.get::<_, bool>(0)
        )?;
        let key = if use_account {
            let proof = &v["account_identity"];
            let candidate = field(proof, "key")?;
            verify(candidate, challenge, field(proof, "signature")?)?;
            candidate
        } else {
            key
        };
        let id = match tx
            .query_row(
                "SELECT id,sub FROM devices WHERE public_key=?",
                [key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        {
            Some((id, owner)) => {
                if owner != sub {
                    return Err(RegistrationDenial::BoundToOtherAccount.into());
                }
                id
            }
            None => {
                let id = rand::random_range(100000000..1000000000).to_string();
                tx.execute(
                    "INSERT INTO devices(id,sub,public_key,name,enabled,policy) VALUES(?,?,?,?,1,4095)",
                    (&id, sub, key, dev),
                )?;
                id
            }
        };
        let blocked: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM login_denials WHERE (scope='user' AND subject=?) OR (scope='device' AND subject=?))",
            (sub,&id), |r| r.get(0)
        )?;
        if blocked {
            return Err(RegistrationDenial::LoginDisabled.into());
        }
        audit(&tx, sub, "login", &id)?;
        tx.commit()?;
        let token = nonce();
        let expires = now() + 210 * 86400;
        self.sql
            .execute("DELETE FROM device_logins WHERE expires<=unixepoch()", [])?;
        self.sql.execute(
            "INSERT INTO device_logins VALUES(?,?,?,?)",
            (hash(&token), &id, sub, expires as i64),
        )?;
        self.auth.insert(
            hash(&token),
            Login {
                sub: sub.into(),
                device: id.clone(),
                expires,
            },
        );
        let mut session = json!({"id":id,"token":token,"expires":expires,"relay":self.addr,"cert":self.cert});
        if use_account {
            session["used_account_identity"] = json!(true);
        }
        Ok(session)
    }
    fn admin(&mut self, op: &str, v: &V) -> Result<V> {
        let c = &self.sql;
        match op {
            "overview" => {
                return Ok(json!({
 "users":membership::admin_users(c)?,
 "devices":rows(c,"SELECT id,sub,name,enabled,policy,last_seen FROM devices",[])?,
 "services":rows(c,"SELECT * FROM services WHERE active=1",[])?,
 "sessions":rows(c,"SELECT * FROM sessions ORDER BY started DESC LIMIT 500",[])?,
 "traffic":rows(c,"SELECT month,sub,device,kind,target,business,bytes FROM traffic LEFT JOIN business_types USING(business) ORDER BY month DESC LIMIT 1000",[])?,
 "totals":rows(c,"SELECT sub,kind,sum(bytes) AS bytes FROM traffic LEFT JOIN business_types USING(business) WHERE month=strftime('%Y-%m','now','+8 hours') GROUP BY sub,kind ORDER BY sub,kind",[])?,
 "orders":rows(c,"SELECT * FROM orders WHERE state!='quote' ORDER BY created DESC LIMIT 500",[])?,
 "periods":rows(c,"SELECT * FROM periods ORDER BY id DESC LIMIT 500",[])?,
 "audit":rows(c,"SELECT * FROM audit ORDER BY id DESC LIMIT 500",[])?}));
            }
            "grant" => {
                let sub = field(v, "id")?;
                let months = num(v, "months")?;
                ensure!((1..=120).contains(&months));
                let tx = c.unchecked_transaction()?;
                membership::grant(&tx, sub, field(v, "plan")?, months, "gift")?;
                tx.commit()?;
            }
            "policy" => {
                let id = field(v, "id")?;
                let enabled = v["enabled"].as_bool().context("enabled")?;
                let p = num(v, "policy")?;
                ensure!(p <= ALL as u64);

                let scope = field(v, "type")?;
                let tx = c.unchecked_transaction()?;
                let n = match scope {
                    "user" => c.execute(
                        "UPDATE users SET enabled=?,policy=? WHERE sub=?",
                        params![enabled, p as i64, id],
                    )?,
                    "device" => tx.execute(
                        "UPDATE devices SET enabled=?,policy=? WHERE id=?",
                        params![enabled, p as i64, id],
                    )?,
                    _ => bail!("bad type"),
                };
                ensure!(n == 1);
                let deny_login = !enabled || p & LOGIN as u64 == 0;
                if v["vibeAdmin"] == true {
                    tx.execute(
                        "INSERT OR REPLACE INTO vibe_ceiling VALUES(?,?,?)",
                        params![scope, id, p as u32 & (VIBE_USE | VIBE_HOST)],
                    )?;
                }
                if deny_login {
                    tx.execute(
                        if scope == "user" {
                            "DELETE FROM device_logins WHERE sub=?"
                        } else {
                            "DELETE FROM device_logins WHERE device=?"
                        },
                        [id],
                    )?;
                    tx.execute(
                        "INSERT OR IGNORE INTO login_denials(scope,subject) VALUES(?,?)",
                        (scope, id),
                    )?;
                } else {
                    tx.execute(
                        "DELETE FROM login_denials WHERE scope=? AND subject=?",
                        (scope, id),
                    )?;
                }
                tx.commit()?;
                if deny_login {
                    self.auth.retain(|_, u| {
                        if scope == "user" {
                            u.sub != id
                        } else {
                            u.device != id
                        }
                    });
                }
            }
            "revoke" => {
                c.execute("UPDATE services SET active=0 WHERE id=?", [field(v, "id")?])?;
            }
            "stop" => self.stop(field(v, "id")?, "admin")?,
            _ => bail!("unknown operation"),
        }
        audit(&self.sql, "admin", op, field(v, "id")?)?;
        self.sweep()?;
        Ok(json!({"ok":true}))
    }
    fn call(&mut self, token: &str, op: &str, v: &V) -> Result<V> {
        if op == "challenge" {
            ensure!(self.challenges.len() < 2000);
            let n = nonce();
            self.challenges.insert(n.clone(), now() + 180);
            return Ok(json!({"challenge":n,"relay":self.addr,"cert":self.cert}));
        }
        if let Some(op) = op.strip_prefix("admin-") {
            ensure!(
                !self.admin.is_empty() && hash(token) == self.admin,
                "administrator required"
            );
            return self.admin(op, v);
        }
        let user = self
            .auth
            .get(&hash(token))
            .filter(|l| l.expires > now())
            .context("expired")?
            .clone();
        let id = &user.device;
        let c = &self.sql;
        if op == "logout" {
            c.execute("DELETE FROM device_logins WHERE device=?", [id])?;
            self.auth.retain(|_, v| &v.device != id);
            audit(c, &user.sub, "logout", id)?;
            self.sweep()?;
            return Ok(json!({}));
        }
        if op == "status" {
            let name: String = c.query_row(
                "SELECT u.name FROM devices d JOIN users u USING(sub) WHERE d.id=? AND u.sub=?",
                (id, &user.sub),
                |r| r.get(0),
            ).optional()?.context("expired")?;
            let p = self.policy(id).map(|t| t.1).unwrap_or(0);
            if p & LOGIN == 0 {
                return Ok(json!({"enabled":false,"id":id}));
            }
            let platform = match v["platform"].as_str() {
                Some("windows") => "windows",
                Some("macos") => "macos",
                _ => "unknown",
            };
            c.execute(
                "UPDATE devices SET last_seen=unixepoch(),platform=?,pair_version=? WHERE id=?",
                (
                    platform,
                    match v["pairVersion"].as_u64() {
                        Some(3) => 3,
                        Some(2) => 2,
                        _ => 0,
                    },
                    id,
                ),
            )?;
            if v["pairVersion"] == 3 {
                c.execute("INSERT OR IGNORE INTO owner_links SELECT d.id,?1,?2,'v2-'||lower(hex(randomblob(16))) FROM devices d WHERE d.id<>?1 AND d.sub=?2 AND d.pair_version=3",params![id,user.sub])?;
                c.execute("INSERT OR IGNORE INTO owner_links SELECT ?1,d.id,?2,'v2-'||lower(hex(randomblob(16))) FROM devices d WHERE d.id<>?1 AND d.sub=?2 AND d.pair_version=3",params![id,user.sub])?;
            }
            let code = c
                .query_row(
                    "SELECT code FROM account_share_codes WHERE sub=?",
                    [&user.sub],
                    |r| r.get::<_, String>(0),
                )
                .optional()?;
            let code = match code {
                Some(code) => code,
                None => {
                    let code = nonce()[..20].to_uppercase();
                    c.execute(
                        "INSERT INTO account_share_codes(sub,code) VALUES(?,?)",
                        (&user.sub, &code),
                    )?;
                    code
                }
            };
            let tickets: Vec<_> = self
                .live
                .values()
                .filter(|l| !l.started && l.b.request.target == *id)
                .map(|l| l.b.clone())
                .collect();
            let active: Vec<_> = self
                .live
                .values()
                .filter(|l| l.a.src == *id || l.a.request.target == *id)
                .map(|l| l.a.id.clone())
                .collect();
            let (membership, membership_dates) = membership::status(c, &user.sub)?;
            return Ok(
                json!({"enabled":true,"cert":self.cert,"relay":self.addr,"id":id,"policy":p,"tickets":tickets,"active":active,
 "vibeVersion":1,"vibeInbound":rows(c,"SELECT src AS device,credential,revision FROM vibe_pairs WHERE host=? AND vibe=1",[id])?,"vibePairs":rows(c,"SELECT host AS device,credential,revision FROM vibe_pairs WHERE src=? AND recipient=? AND vibe=1",params![id,user.sub])?,
 "ownerPolicy":self.owner_policy(id)?,"ownerLinks":rows(c,"SELECT l.src,l.host,l.credential FROM owner_links l JOIN devices a ON a.id=l.src AND a.sub=l.sub JOIN devices b ON b.id=l.host AND b.sub=l.sub WHERE l.sub=?1 AND (l.src=?2 OR l.host=?2) AND a.enabled AND b.enabled AND a.pair_version=3 AND b.pair_version=3",params![user.sub,id])?,
 "pairVersion":3,"pairRequests":self.pending(id),"pairAccess":rows(c,"SELECT host AS device,credential,revision FROM vibe_pairs WHERE recipient=? AND src=? AND standard=1",params![user.sub,id])?,
 "shareCode":code,
 "shares":rows(c,"SELECT s.device,u.name,s.created,s.grant_id AS grantId FROM device_shares s JOIN devices d ON d.id=s.device JOIN users u ON u.sub=s.recipient WHERE d.sub=?", [&user.sub])?,
 "devices":rows(c,"SELECT d.id,d.name,d.last_seen,d.platform,d.pair_version,d.sub=?1 AS mine,
 (d.sub<>?1 AND NOT EXISTS(SELECT 1 FROM device_shares s WHERE s.device=d.id AND s.recipient=?1) AND NOT EXISTS(SELECT 1 FROM vibe_pairs p WHERE p.host=d.id AND p.recipient=?1 AND p.src=?2 AND p.standard=1)) AS vibe_only
 FROM devices d JOIN users u USING(sub)
 WHERE d.enabled AND u.enabled AND (d.policy & u.policy & 1) != 0
 AND (d.sub=?1 OR EXISTS(SELECT 1 FROM device_shares s WHERE s.device=d.id AND s.recipient=?1) OR EXISTS(SELECT 1 FROM vibe_pairs p WHERE p.host=d.id AND p.recipient=?1 AND p.src=?2 AND p.standard=1) OR (?3 AND EXISTS(SELECT 1 FROM vibe_pairs v WHERE v.host=d.id AND v.recipient=?1 AND v.src=?2))) ORDER BY d.name,d.id",params![user.sub,id,v["vibeVersion"]==1])?,
 "services":rows(c,"SELECT * FROM services WHERE active AND (owner=? OR grantee=?)",(id,id))?,
 "traffic":rows(c,"SELECT * FROM traffic WHERE sub=? ORDER BY month DESC LIMIT 200",[&user.sub])?,
 "account":{"sub":user.sub,"name":name},
 "membership":membership,"membership_dates":membership_dates,"plans":membership::plans(),
 "orders":rows(c,"SELECT id,plan,state,amount_fen,created,paid_at FROM orders WHERE sub=? AND state!='quote' ORDER BY created DESC LIMIT 100",[&user.sub])?,
 "sessions":rows(c,"SELECT * FROM sessions WHERE src=? OR dst=? ORDER BY started DESC LIMIT 60",(id,id))?}),
            );
        }
        let (_, p) = self.policy(id)?;
        ensure!(p & LOGIN != 0);
        if matches!(
            op,
            "pair"
                | "pairStep"
                | "pairPoll"
                | "revokeCredential"
                | "removeSharedDevice"
                | "mappingReady"
                | "mappingTest"
        ) {
            return self.pair_call(&user, op, v);
        }
        match op {
            "vibePolicy" => {
                let bits = VIBE_HOST | VIBE_USE;
                let mask = u32::try_from(num(v, "mask")?)?;
                ensure!(mask & !bits == 0);
                let tx = c.unchecked_transaction()?;
                for (scope, key) in [("user", &user.sub), ("device", id)] {
                    let ceiling = tx
                        .query_row(
                            "SELECT mask FROM vibe_ceiling WHERE scope=? AND subject=?",
                            params![scope, key],
                            |r| r.get::<_, u32>(0),
                        )
                        .optional()?
                        .unwrap_or(bits);
                    ensure!(mask as u32 & !ceiling == 0, "disabled by administrator");
                }
                tx.execute(
                    "UPDATE users SET policy=policy|? WHERE sub=?",
                    params![mask, user.sub],
                )?;
                ensure!(
                    tx.execute(
                        "UPDATE devices SET policy=(policy & ?) | ? WHERE id=? AND sub=?",
                        params![!bits, mask, id, user.sub]
                    )? == 1
                );
                audit(&tx, id, "vibePolicy", &mask.to_string())?;
                tx.commit()?;
                self.sweep()?;
                return Ok(json!({"mask":mask}));
            }
            "rename" => {
                let name = field(v, "name")?.trim();
                ensure!(
                    (1..=48).contains(&name.chars().count()) && !name.chars().any(char::is_control)
                );
                let dev = field(v, "device")?;
                ensure!(
                    c.execute(
                        "UPDATE devices SET name=? WHERE id=? AND sub=?",
                        (name, dev, &user.sub)
                    )? == 1
                );
                audit(c, &user.sub, "rename", dev)?;
                return Ok(json!({"ok":true}));
            }
            "quote" => return membership::quote(c, &user.sub, field(v, "plan")?),
            "share" => {
                let device = field(v, "device")?;
                let code = field(v, "code")?.trim().to_ascii_uppercase();
                let tx = c.unchecked_transaction()?;
                let changed=tx.execute("INSERT OR IGNORE INTO device_shares(device,recipient)
                    SELECT d.id,a.sub FROM devices d JOIN account_share_codes a ON a.code=? JOIN users u ON a.sub=u.sub
                    WHERE d.id=? AND d.sub=? AND d.enabled AND u.enabled AND a.sub<>d.sub",
                    (&code,device,&user.sub))?;
                ensure!(changed == 1, "invalid_share");
                audit(&tx, id, "share", device)?;
                tx.commit()?;
                Ok(json!({}))
            }
            "unshare" => {
                let device = field(v, "device")?;
                let tx = c.unchecked_transaction()?;
                let recipient:String=tx.query_row("DELETE FROM device_shares WHERE grant_id=? AND device=? AND EXISTS(SELECT 1 FROM devices WHERE id=? AND sub=?) RETURNING recipient",
                    (num(v,"grantId")? as i64,device,device,&user.sub),|r|r.get(0))?;
                audit(&tx, id, "unshare", device)?;
                tx.commit()?;
                let affected = self
                    .live
                    .iter()
                    .filter(|(_, l)| {
                        l.a.request.target == device
                            && self
                                .auth
                                .values()
                                .any(|a| a.device == l.a.src && a.sub == recipient)
                    })
                    .map(|(sid, _)| sid.clone())
                    .collect::<Vec<_>>();
                for sid in affected {
                    self.stop(&sid, "unshared")?;
                }
                Ok(json!({}))
            }
            "publish" => {
                ensure!(p & PUBLISH != 0);
                let proto = field(v, "protocol")?;
                ensure!(matches!(proto, "tcp" | "udp"));
                let port = u16::try_from(num(v, "port")?)?;
                ensure!(port > 0);
                let peer = field(v, "grantee")?;
                ensure!(id != peer);
                self.policy(peer)?;
                let sid = nonce();
                c.execute(
                    "INSERT INTO services(id,owner,name,protocol,port,grantee) VALUES(?,?,?,?,?,?)",
                    params![sid, id, field(v, "name")?, proto, port, peer],
                )?;
                audit(c, id, "publish", &sid)?;
                Ok(json!({"id":sid}))
            }
            "unpublish" => {
                let sid = field(v, "id")?;
                ensure!(
                    c.execute(
                        "UPDATE services SET active=0 WHERE owner=? AND id=?",
                        (id, sid)
                    )? == 1
                );
                audit(c, id, op, sid)?;
                self.sweep()?;
                Ok(json!({}))
            }
            "start" => {
                let r: Request = serde_json::from_value(v.clone())?;
                let service = self.validate(id, &r)?;
                ensure!(
                    self.live
                        .values()
                        .filter(|s| s.a.src == *id
                            && (s.a.request.kind == "vibe") == (r.kind == "vibe"))
                        .count()
                        < if r.kind == "vibe" { 20 } else { 32 },
                    "too many sessions"
                );
                let sid = nonce();
                let expires = now() + 30;
                c.execute("INSERT INTO sessions(id,payer,src,dst,kind,route,service,entry,inline_spec) VALUES(?,?,?,?,?,?,?,?,?)",params![sid,user.sub,id,r.target,r.kind,r.route,r.service.as_ref().filter(|i|!i.starts_with("inline:")),r.entry,r.service.as_ref().filter(|i|i.starts_with("inline:"))])?;
                let a = Ticket {
                    owner_secret: self.owner_link(id, &r)?.then(nonce),
                    id: sid.clone(),
                    src: id.clone(),
                    request: r,
                    service,
                    expires,
                    token: nonce(),
                };
                if a.request.route == "relay" {
                    c.execute(
                        "INSERT OR IGNORE INTO business_types(business,kind,target) VALUES(?,?,?)",
                        (a.key(), &a.request.kind, &a.request.target),
                    )?;
                }
                let mut b = a.clone();
                b.token = nonce();
                audit(c, id, op, &sid)?;
                self.live.insert(
                    sid,
                    Live {
                        punch: None,
                        a: a.clone(),
                        b,
                        started: false,
                        until: expires,
                        stop: watch::channel(false).0,
                        allocation: None,
                    },
                );
                Ok(serde_json::to_value(a)?)
            }
            "stop" => {
                let sid = field(v, "id")?;
                let l = self.live.get(sid).context("no session")?;
                ensure!(l.a.src == *id || l.a.request.target == *id);
                audit(c, id, op, sid)?;
                self.stop(sid, "user")?;
                Ok(json!({}))
            }
            _ => bail!("invalid operation"),
        }
    }
}
fn field_long<'a>(v: &'a V, k: &str) -> Result<&'a str> {
    v[k].as_str().context("token missing")
}
fn api(db: Shared, op: String, token: String, v: V) -> Result<V> {
    if op == "login" {
        let provider = env::var("SNV_ISSUER")?;
        ensure!(provider.starts_with("https://") || provider.starts_with("http://127.0.0.1:"));
        let http = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let keys: V = http
            .get(format!("{provider}/oauth2/jwks"))
            .send()?
            .error_for_status()?
            .json()?;
        let id = login::verify_token(
            field_long(&v, "id_token")?,
            &provider,
            &keys,
            Some(field(&v, "challenge")?),
        )?;
        let claims = login::verify_token(&token, &provider, &keys, None)?;
        let u: V = http
            .get(format!("{provider}/oauth2/userinfo"))
            .bearer_auth(&token)
            .send()?
            .error_for_status()?
            .json()?;
        let sub = field(&u, "sub")?;
        ensure!(id["sub"] == sub && claims["sub"] == sub);
        let mut d = db.lock().unwrap();
        return d.register(sub, u["username"].as_str().unwrap_or(sub), &v);
    }
    if op == "checkout" {
        let user = {
            let d = db.lock().unwrap();
            let user = d.auth.get(&hash(&token)).context("login")?;
            ensure!(user.expires > now() && d.policy(&user.device)?.1 & LOGIN != 0);
            user.sub.clone()
        };
        return membership::checkout(&db, &user, &v);
    }
    db.lock().unwrap().call(&token, &op, &v)
}
async fn handler(
    State(db): State<Shared>,
    Path(op): Path<String>,
    headers: HeaderMap,
    Json(v): Json<V>,
) -> Result<Json<V>, (StatusCode, Json<V>)> {
    let token = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_string();
    let res = tokio::task::spawn_blocking(move || api(db, op, token, v)).await;
    match res {
        Ok(Ok(data)) => Ok(Json(data)),
        Ok(Err(e)) if e.to_string() == "expired" => {
            Err((StatusCode::UNAUTHORIZED, Json(json!({"error":"expired"}))))
        }
        Ok(Err(e)) => {
            let code = e.downcast_ref::<RegistrationDenial>().map(ToString::to_string);
            Err((
                StatusCode::FORBIDDEN,
                Json(json!({"error":code.as_deref().unwrap_or("denied_or_invalid_request")})),
            ))
        }
        _ => Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error":"denied_or_invalid_request"})),
        )),
    }
}
#[tokio::main]
async fn main() -> Result<()> {
    let key = env::var("SNV_ADMIN_TOKEN")?;
    ensure!(key.len() >= 32);
    let listen: SocketAddr = env::var("SNV_HTTP")
        .unwrap_or("127.0.0.1:8844".into())
        .parse()?;
    ensure!(listen.ip().is_loopback(), "HTTPS reverse proxy required");
    let (ep, cert) = link::endpoint(
        env::var("SNV_BIND")
            .unwrap_or("0.0.0.0:4434".into())
            .parse()?,
    )?;
    let sql = Connection::open(env::var("SNV_DB").unwrap_or("network.sqlite".into()))?;
    let db = Arc::new(Mutex::new(Db::new(
        sql,
        hash(&key),
        cert,
        env::var("SNV_RELAY")?,
    )?));
    tokio::spawn(relay::serve(ep, db.clone()));
    let janitor = db.clone();
    std::thread::spawn(move || {
        loop {
            if janitor.lock().unwrap().sweep().is_err() {
                eprintln!("policy check failed");
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
    let state = db.clone();
    std::thread::spawn(move || {
        loop {
            if membership::reconcile(&state).is_err() {
                eprintln!("order reconciliation pending");
            }
            std::thread::sleep(std::time::Duration::from_secs(10));
        }
    });
    let app = Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!(concat!(env!("OUT_DIR"), "/index.html"))) }),
        )
        .route(
            "/admin.js",
            get(|| async {
                (
                    [("content-type", "text/javascript")],
                    include_str!(concat!(env!("OUT_DIR"), "/admin.js")),
                )
            }),
        )
        .route(
            "/admin.css",
            get(|| async {
                (
                    [("content-type", "text/css")],
                    include_str!(concat!(env!("OUT_DIR"), "/admin.css")),
                )
            }),
        )
        .route("/health", get(|| async { "ok" }))
        .route("/api/v1/{op}", post(handler))
        .layer(axum::extract::DefaultBodyLimit::max(16384))
        .with_state(db);
    axum::serve(tokio::net::TcpListener::bind(listen).await?, app).await?;
    Ok(())
}
#[cfg(test)]
mod tests;
