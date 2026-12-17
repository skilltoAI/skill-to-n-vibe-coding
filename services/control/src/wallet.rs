use super::*;
use std::time::Duration;

#[derive(Debug)]
struct Declined;
impl std::fmt::Display for Declined {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("insufficient points")
    }
}
impl std::error::Error for Declined {}

fn platform(op: &str, body: V) -> Result<V> {
    #[cfg(not(test))]
    let base = env::var("SNV_WALLET")?;
    #[cfg(test)]
    let base = TEST.get().unwrap().clone();
    ensure!(base.starts_with("https://") || base.starts_with("http://127.0.0.1:"));
    let http = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()?;
    let url = format!("{base}/{op}");
    let q = if op == "balance" {
        http.get(url).query(&body)
    } else {
        http.post(url).json(&body)
    };
    let r = q.bearer_auth(token()?).send()?;
    let status = r.status();
    let v: V = r.json()?;
    if op == "reservations" && status.as_u16() == 402 && v["code"] == "insufficient_points" {
        return Err(Declined.into());
    }
    ensure!(
        status.is_success() && v["success"] == true,
        "wallet refused"
    );
    Ok(v["data"].clone())
}
pub fn balance(sub: &str) -> Result<u64> {
    num(
        &platform("balance", json!({"sub":sub}))?,
        "available_points",
    )
}
pub struct Allocation {
    pub id: String,
    pub sub: String,
    pub device: String,
    pub business: String,
    pub month: String,
    pub total: u64,
    pub sent: u64,
    pub received: u64,
    pub inflight: u64,
}
pub fn month(db: &Connection) -> Result<String> {
    Ok(
        db.query_row("SELECT strftime('%Y-%m','now','+8 hours')", [], |r| {
            r.get(0)
        })?,
    )
}
fn hold(sub: &str, id: &str, n: u64) -> Result<String> {
    let v = platform(
        "reservations",
        json!({"sub":sub,"idempotency_key":id,"points":n}),
    )?;
    ensure!(num(&v, "points")? == n);
    Ok(field(&v, "reservation_id")?.into())
}
pub fn allocate(db: &Shared, sid: &str) -> Result<()> {
    let (t, sub) = {
        let d = db.lock().unwrap();
        let l = d.live.get(sid).context("expired")?;
        (l.a.clone(), d.policy(&l.a.src)?.0)
    };
    let points = balance(&sub)?.min(10);
    ensure!(points > 0);
    let id = nonce();
    db.lock().unwrap().sql.execute(
        "INSERT INTO holds(id,sub,points,state) VALUES(?,?,?,'creating')",
        (&id, &sub, points as i64),
    )?;
    let ext = match hold(&sub, &id, points) {
        Ok(x) => x,
        Err(e) => {
            db.lock().unwrap().sql.execute(
                "UPDATE holds SET state=? WHERE id=?",
                (
                    if e.is::<Declined>() {
                        "declined"
                    } else {
                        "unknown"
                    },
                    &id,
                ),
            )?;
            return Err(e);
        }
    };
    let mut d = db.lock().unwrap();
    d.sql.execute(
        "UPDATE holds SET external_id=?,state='release' WHERE id=?",
        (&ext, &id),
    )?;
    let (_, _, uc, dc) = d.policy(&t.src)?;
    let mon = month(&d.sql)?;
    let key = t.key();
    let (u,dev,b):(u64,u64,u64)=d.sql.query_row("SELECT COALESCE(sum(bytes),0),COALESCE(sum(CASE WHEN device=? THEN bytes ELSE 0 END),0),COALESCE(sum(CASE WHEN business=? THEN bytes ELSE 0 END),0) FROM traffic WHERE month=? AND sub=?",params![t.src,key,mon,sub],|r|Ok((r.get::<_,i64>(0)? as u64,r.get::<_,i64>(1)? as u64,r.get::<_,i64>(2)? as u64)))?;
    let mut total = points * UNIT;
    for (limit, used, scope) in [(uc, u, 0), (dc, dev, 1), (t.request.limit, b, 2)] {
        if scope == 2 && limit == 0 {
            continue;
        }
        let pending: u64 = d
            .live
            .values()
            .filter_map(|l| l.allocation.as_ref())
            .filter(|a| {
                a.month == mon
                    && a.sub == sub
                    && match scope {
                        1 => a.device == t.src,
                        2 => a.business == key,
                        _ => true,
                    }
            })
            .map(|a| a.total)
            .sum();
        total = total.min(limit.saturating_sub(used + pending));
    }
    ensure!(total > 0 && d.live.contains_key(sid), "quota exhausted");
    d.sql
        .execute("UPDATE holds SET state='active' WHERE id=?", [&id])?;
    d.live.get_mut(sid).unwrap().allocation = Some(Allocation {
        id,
        sub,
        device: t.src,
        business: key,
        month: mon,
        total,
        sent: 0,
        received: 0,
        inflight: 0,
    });
    Ok(())
}
impl Allocation {
    pub fn checkpoint(&mut self, c: &mut Connection, sid: &str, end: bool) -> Result<()> {
        let n = self.sent + self.received;
        if n == 0 && !end {
            return Ok(());
        }
        let delta = n;
        let tx = c.transaction()?;
        tx.execute("INSERT INTO traffic(month,sub,device,business,bytes) VALUES(?,?,?,?,?) ON CONFLICT(month,sub,device,business) DO UPDATE SET bytes=bytes+excluded.bytes",params![self.month,self.sub,self.device,self.business,delta as i64])?;
        tx.execute(
            "UPDATE sessions SET sent=sent+?,received=received+? WHERE id=?",
            params![self.sent as i64, self.received as i64, sid],
        )?;
        tx.execute(
            "UPDATE holds SET bytes=bytes+?,state=? WHERE id=?",
            params![delta as i64, if end { "settle" } else { "active" }, self.id],
        )?;
        if end {
            finalize(&tx, &self.id)?;
        }
        tx.commit()?;
        self.total -= n;
        self.sent = 0;
        self.received = 0;
        Ok(())
    }
    pub fn finish(mut self, c: &mut Connection, sid: &str) -> Result<()> {
        self.checkpoint(c, sid, true)
    }
}
pub fn finalize(tx: &Connection, id: &str) -> Result<()> {
    let (sub, bytes, tail): (String, i64, i64) = tx.query_row(
        "SELECT sub,bytes,tail FROM holds JOIN users USING(sub) WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    tx.execute(
        "UPDATE users SET tail=? WHERE sub=?",
        ((bytes + tail) % UNIT as i64, sub),
    )?;
    tx.execute(
        "UPDATE holds SET used=?,state='settle' WHERE id=?",
        ((bytes + tail) / UNIT as i64, id),
    )?;
    Ok(())
}
pub fn reconcile(db: &Shared) -> Result<()> {
    let work = {
        let d = db.lock().unwrap();
        rows(
            &d.sql,
            "SELECT * FROM holds WHERE state IN ('settle','release','unknown') ORDER BY created LIMIT 64",
            [],
        )?
    };
    for h in work.as_array().unwrap() {
        if resolve(db, h).is_err() {
            continue;
        }
    }
    Ok(())
}
fn resolve(db: &Shared, h: &V) -> Result<()> {
    let sub = field(h, "sub")?;
    let id = field(h, "id")?;
    let points = num(h, "points")?;
    let used = num(h, "used")?;
    if h["state"] == "unknown" {
        let ext = match hold(sub, id, points) {
            Ok(ext) => ext,
            Err(e) if e.is::<Declined>() => {
                db.lock()
                    .unwrap()
                    .sql
                    .execute("UPDATE holds SET state='declined' WHERE id=?", [id])?;
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        db.lock().unwrap().sql.execute(
            "UPDATE holds SET external_id=?,state='release' WHERE id=?",
            (&ext, id),
        )?;
        return Ok(());
    }
    let ext = field(h, "external_id")?;
    let state = if h["state"] == "settle" && used > 0 {
        let v = platform(
            "settlements",
            json!({"sub":sub,"reservation_id":ext,"idempotency_key":format!("s-{id}"),"points":used}),
        )?;
        ensure!(v["reservation_id"] == ext && num(&v, "points")? == used);
        if used == points { "done" } else { "release" }
    } else {
        let v = platform(
            "releases",
            json!({"sub":sub,"reservation_id":ext,"idempotency_key":format!("r-{id}")}),
        )?;
        ensure!(v["reservation_id"] == ext);
        "done"
    };
    db.lock()
        .unwrap()
        .sql
        .execute("UPDATE holds SET state=? WHERE id=?", (state, id))?;
    Ok(())
}

#[cfg(test)]
static TEST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
#[cfg(test)]
pub fn test_platform(url: String) {
    TEST.set(url).unwrap()
}
#[cfg(test)]
fn token() -> Result<String> {
    Ok("test".into())
}
#[cfg(not(test))]
fn token() -> Result<String> {
    Ok(env::var("SNV_WALLET_TOKEN")?)
}
