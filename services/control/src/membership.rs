use super::*;
pub struct Usage {
    pub sub: String,
    pub business: String,
    pub device: String,
    pub sent: u64,
    pub received: u64,
}
impl Usage {
    pub fn checkpoint(&mut self, c: &mut Connection, sid: &str, _end: bool) -> Result<()> {
        if self.sent + self.received == 0 {
            return Ok(());
        }
        let tx = c.transaction()?;
        tx.execute("INSERT INTO traffic(month,sub,device,business,bytes) VALUES(strftime('%Y-%m','now','+8 hours'),?,?,?,?) ON CONFLICT(month,sub,device,business) DO UPDATE SET bytes=bytes+excluded.bytes",params![self.sub,self.device,self.business,(self.sent+self.received) as i64])?;
        tx.execute(
            "UPDATE sessions SET sent=sent+?,received=received+? WHERE id=?",
            params![self.sent as i64, self.received as i64, sid],
        )?;
        tx.commit()?;
        self.sent = 0;
        self.received = 0;
        Ok(())
    }
    pub fn finish(mut self, c: &mut Connection, id: &str) -> Result<()> {
        self.checkpoint(c, id, true)
    }
}
pub fn register(c: &Connection, sub: &str, name: &str) -> Result<()> {
    c.execute("INSERT INTO users(sub,name,enabled,policy) VALUES(?,?,1,4095) ON CONFLICT(sub) DO UPDATE SET name=excluded.name",(sub,name))?;
    if c.execute("INSERT OR IGNORE INTO trial_history VALUES(?)", [sub])? == 1 {
        c.execute("INSERT INTO periods(sub,plan,start,until,source) VALUES(?,'relay',unixepoch(),unixepoch()+259200,'trial')",[sub])?;
    }
    Ok(())
}
pub fn current(c: &Connection, sub: &str) -> Result<V> {
    let r = rows(
        c,
        "SELECT plan,start,until,source FROM periods WHERE sub=? AND start<=unixepoch() AND until>unixepoch() ORDER BY plan DESC LIMIT 1",
        [sub],
    )?;
    Ok(if r[0].is_null() {
        json!({"plan":"none","until":0,"source":""})
    } else {
        r[0].clone()
    })
}
pub fn allows(c: &Connection, sub: &str, route: &str) -> Result<()> {
    let p = current(c, sub)?;
    ensure!(
        p["plan"] == "relay" || (route == "direct" && p["plan"] == "direct"),
        "membership required"
    );
    Ok(())
}
fn month(c: &Connection, start: i64, count: u64) -> Result<i64> {
    Ok(c.query_row("WITH x(d) AS (SELECT datetime(?1,'unixepoch','+8 hours')),y(m) AS (SELECT date(d,'start of month','+'||?2||' months') FROM x) SELECT unixepoch(m||' '||time(d),'+'||(min(cast(strftime('%d',d) as integer),cast(strftime('%d',m,'+1 month','-1 day') as integer))-1)||' days','-8 hours') FROM x,y",(start,count as i64),|r|r.get(0))?)
}
pub fn grant(c: &Connection, sub: &str, plan: &str, count: u64, source: &str) -> Result<()> {
    ensure!(matches!(plan, "relay" | "direct"));
    let t = now() as i64;
    let start:i64=c.query_row("SELECT max(?1,coalesce(max(until),0)) FROM periods WHERE sub=?2 AND (?3='direct' OR plan='relay')",(t,sub,plan),|r|r.get(0))?;
    let end = month(c, start, count)?;
    if plan == "relay" {
        c.execute("UPDATE periods SET start=max(start,?1)+?2,until=until+?2 WHERE sub=?3 AND plan='direct' AND until>?1",(start,end-start,sub))?;
    }
    ensure!(c.execute("INSERT INTO periods(sub,plan,start,until,source) SELECT sub,?,?,?,? FROM users WHERE sub=?",(plan,start,end,source,sub))?==1);
    Ok(())
}
pub fn plans() -> V {
    json!([{"plan":"direct","amount_fen":2400},{"plan":"relay","amount_fen":9900}])
}
pub fn quote(c: &Connection, sub: &str, plan: &str) -> Result<V> {
    let mut amount = match plan {
        "direct" => 2400,
        "relay" => 9900,
        _ => bail!("plan"),
    };
    let pending = rows(
        c,
        "SELECT id AS key,plan,amount_fen,upgrade_until,created FROM orders WHERE sub=? AND state='pending'",
        [sub],
    )?;
    if !pending[0].is_null() {
        let o = &pending[0];
        ensure!(o["plan"] == plan, "pending order");
        return Ok(
            json!({"key":o["key"],"plan":plan,"amount_fen":o["amount_fen"],"upgrade":num(o,"upgrade_until")?>0,"expires":num(o,"created")?+600}),
        );
    }
    let p = current(c, sub)?;
    let mut until = 0;
    let t = now();
    if plan == "relay" && p["plan"] == "direct" {
        until = num(&p, "until")?;
        ensure!(until > t + 1920, "renew before upgrading");
        amount = (7500 * until.saturating_sub(t))
            .div_ceil(until - num(&p, "start")?)
            .max(1);
    }
    let key = nonce();
    c.execute(
        "DELETE FROM orders WHERE state='quote' AND created<unixepoch()-600",
        [],
    )?;
    c.execute(
        "INSERT INTO orders(id,sub,plan,amount_fen,state,created,upgrade_until) VALUES(?,?,?,?,'quote',?,?)",
        params![key, sub, plan, amount as i64, t as i64, until as i64],
    )?;
    Ok(json!({"plan":plan,"amount_fen":amount,"upgrade":until>0,"expires":t+600,"key":key}))
}
fn platform(path: &str, o: &V) -> Result<V> {
    let base = env::var("SNV_WALLET")?;
    ensure!(base.starts_with("https://"));
    let v: V = reqwest::blocking::Client::builder()
        .user_agent("skillto-n-vibe/2.0")
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(8))
        .build()?
        .post(format!("{base}/{path}"))
        .bearer_auth(env::var("SNV_WALLET_TOKEN")?)
        .json(o)
        .send()?
        .error_for_status()?
        .json()?;
    ensure!(v["success"] == true);
    Ok(v["data"].clone())
}
pub fn checkout(db: &Shared, sub: &str, v: &V) -> Result<V> {
    let o = {
        let d = db.lock().unwrap();
        let c = &d.sql;
        let key = field(v, "key")?;
        ensure!(c.execute("UPDATE orders SET state='pending' WHERE id=? AND sub=? AND state IN ('quote','pending') AND (delivered=1 OR created>unixepoch()-600) AND (upgrade_until=0 OR upgrade_until>unixepoch()+1860) AND plan=? AND amount_fen=?",(key,sub,field(v,"plan")?,num(v,"amount_fen")? as i64))?==1);
        rows(
            c,
            "SELECT id AS order_id,sub,plan,amount_fen,upgrade_until FROM orders WHERE id=?",
            [key],
        )?[0]
            .clone()
    };
    let result = platform("checkout", &o);
    if result.is_err() {
        // No URL was handed to the client. Keep the same key retryable.
        db.lock().unwrap().sql.execute(
            "UPDATE orders SET state='quote' WHERE id=? AND state='pending' AND delivered=0",
            [field(&o, "order_id")?],
        )?;
    } else {
        db.lock().unwrap().sql.execute(
            "UPDATE orders SET delivered=1 WHERE id=?",
            [field(&o, "order_id")?],
        )?;
    }
    result
}
fn settle(c: &Connection, o: &V, r: &V) -> Result<()> {
    for k in ["sub", "order_id", "amount_fen", "plan"] {
        ensure!(o[k] == r[k]);
    }
    let state = field(r, "state")?;
    ensure!(matches!(state, "paid" | "cancelled" | "refunded"));
    let tx = c.unchecked_transaction()?;
    let id = field(o, "order_id")?;
    if tx.execute(
        "UPDATE orders SET state=? WHERE id=? AND state='pending'",
        (state, id),
    )? == 1
        && state == "paid"
    {
        let sub = field(o, "sub")?;
        let end: i64 = tx.query_row("SELECT upgrade_until FROM orders WHERE id=?", [id], |r| {
            r.get(0)
        })?;
        if end > 0 {
            ensure!(tx.execute("UPDATE periods SET plan='relay',source=? WHERE sub=? AND plan='direct' AND until=? AND until>unixepoch()",(id,sub,end))?==1);
        } else {
            grant(&tx, sub, field(o, "plan")?, 1, id)?
        }
    }
    tx.commit()?;
    Ok(())
}
pub fn reconcile(db: &Shared) -> Result<()> {
    let list = rows(
        &db.lock().unwrap().sql,
        "SELECT id AS order_id,sub,plan,amount_fen,upgrade_until FROM orders WHERE state='pending'",
        [],
    )?;
    for o in list.as_array().unwrap() {
        if let Ok(r) = platform("order-status", o) {
            if r["state"] != "pending" {
                let _ = settle(&db.lock().unwrap().sql, o, &r);
            }
        }
    }
    Ok(())
}

#[test]
fn order_replay() -> Result<()> {
    let c = Connection::open_in_memory()?;
    let d = Db::new(c, String::new(), String::new(), String::new())?;
    let c = &d.sql;
    register(c, "n", "N")?;
    c.execute(
        "INSERT INTO orders(id,sub,plan,amount_fen,state,created,upgrade_until) VALUES('k','n','direct',2400,'pending',unixepoch(),0)",
        [],
    )?;
    let o = json!({"order_id":"k","plan":"direct","sub":"n","amount_fen":2400,"state":"paid"});
    let mut forged = o.clone();
    forged["amount_fen"] = json!(1);
    ensure!(settle(c, &o, &forged).is_err());
    settle(c, &o, &o)?;
    settle(c, &o, &o)?;
    ensure!(
        c.query_row("SELECT count(*) FROM periods WHERE source='k'", [], |r| r
            .get::<_, i64>(
            0
        ))? == 1
    );
    ensure!(month(c, 1706659200, 1)? == 1709164800);
    Ok(())
}
