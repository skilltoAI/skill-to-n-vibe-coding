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
    current_at(c, sub, now() as i64)
}

fn current_at(c: &Connection, sub: &str, at: i64) -> Result<V> {
    let r = rows(
        c,
        "SELECT plan,start,until,source FROM periods WHERE sub=?1 AND start<=?2 AND until>?2 ORDER BY plan DESC LIMIT 1",
        (sub, at),
    )?;
    Ok(if r[0].is_null() {
        json!({"plan":"none","until":0,"source":""})
    } else {
        r[0].clone()
    })
}

#[derive(Default, serde::Serialize)]
struct PeriodDates {
    expires_at: Option<i64>,
    last_expired_at: Option<i64>,
    next_start_at: Option<i64>,
}

fn period_dates(c: &Connection, sub: Option<&str>, at: i64) -> Result<HashMap<String, PeriodDates>> {
    let scope = if sub.is_some() { " AND sub=?" } else { "" };
    let mut stmt = c.prepare(&format!(
        "SELECT sub,start,until FROM periods WHERE start<until{scope} ORDER BY sub,start"
    ))?;
    let mut periods = stmt.query(rusqlite::params_from_iter(sub))?;
    let mut users = HashMap::<String, PeriodDates>::new();
    while let Some(row) = periods.next()? {
        let dates = users.entry(row.get(0)?).or_default();
        let start: i64 = row.get(1)?;
        let until: i64 = row.get(2)?;
        if until <= at {
            dates.last_expired_at = dates.last_expired_at.max(Some(until));
        } else if start <= dates.expires_at.unwrap_or(at) {
            dates.expires_at = dates.expires_at.max(Some(until));
        } else if dates.next_start_at.is_none() {
            dates.next_start_at = Some(start);
        }
    }
    Ok(users)
}

pub fn status(c: &Connection, sub: &str) -> Result<(V, V)> {
    let at = now() as i64;
    let dates = period_dates(c, Some(sub), at)?.remove(sub).unwrap_or_default();
    Ok((current_at(c, sub, at)?, serde_json::to_value(dates)?))
}

pub fn admin_users(c: &Connection) -> Result<V> {
    let at = now() as i64;
    let mut dates = period_dates(c, None, at)?;
    let mut users = rows(
        c,
        "WITH payments AS (
            SELECT sub, sum(CASE WHEN state='paid' THEN amount_fen ELSE 0 END) AS paid_fen,
                sum(state='paid') AS paid_count, sum(state='pending') AS pending_count,
                sum(state='refunded') AS refunded_count,
                max(CASE WHEN state='paid' THEN paid_at END) AS last_paid_at
            FROM orders WHERE state IN ('paid','pending','refunded') GROUP BY sub
        ) SELECT u.sub,u.name,u.enabled,u.policy,p.plan AS membership_plan,
            CASE WHEN p.source IN ('trial','gift') THEN p.source
                WHEN p.id IS NOT NULL THEN 'purchase' END AS membership_source,
            p.until AS membership_period_until, coalesce(o.paid_fen,0) AS paid_fen,
            coalesce(o.paid_count,0) AS paid_count, coalesce(o.pending_count,0) AS pending_count,
            coalesce(o.refunded_count,0) AS refunded_count,o.last_paid_at
        FROM users u LEFT JOIN payments o ON o.sub=u.sub
        LEFT JOIN periods p ON p.id=(SELECT id FROM periods WHERE sub=u.sub
            AND start<=?1 AND until>?1 ORDER BY plan DESC LIMIT 1)",
        [at],
    )?;
    for user in users.as_array_mut().unwrap() {
        let dates = dates.remove(field(user, "sub")?).unwrap_or_default();
        user["membership_status"] = json!(if dates.expires_at.is_some() {
            "active"
        } else if dates.next_start_at.is_some() {
            "scheduled"
        } else if dates.last_expired_at.is_some() {
            "expired"
        } else {
            "none"
        });
        user["membership_expires_at"] = json!(dates.expires_at);
        user["membership_last_expired_at"] = json!(dates.last_expired_at);
        user["membership_next_start_at"] = json!(dates.next_start_at);
    }
    Ok(users)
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
    let sub = field(o, "sub")?;
    if state == "refunded" {
        if tx.execute(
            "UPDATE orders SET state='refunded' WHERE id=? AND state IN ('pending','paid')",
            [id],
        )? == 1
        {
            tx.execute(
                "UPDATE periods SET plan='direct',upgrade_id=NULL WHERE sub=? AND upgrade_id=?",
                (sub, id),
            )?;
            tx.execute(
                "UPDATE periods SET until=min(until,unixepoch()) WHERE sub=? AND source=?",
                (sub, id),
            )?;
            audit(&tx, sub, "refund", id)?;
        }
    } else if state == "cancelled" {
        tx.execute(
            "UPDATE orders SET state='cancelled' WHERE id=? AND state='pending'",
            [id],
        )?;
    } else {
        let paid = num(r, "paid_at")? as i64;
        ensure!(paid > 0 && paid <= now() as i64 + 60);
        if tx.execute("UPDATE orders SET state='paid',paid_at=? WHERE id=? AND state='pending' AND created<=?+60",(paid,id,paid))?==1{
            let end:i64=tx.query_row("SELECT upgrade_until FROM orders WHERE id=?",[id],|row|row.get(0))?;
            if end>0 {
                ensure!(paid<end,"payment after expiration");
                // A delayed confirmation never extends the purchased interval.
                let changed=tx.execute("UPDATE periods SET plan='relay',upgrade_id=? WHERE sub=? AND plan='direct' AND until=? AND start<=?",(id,sub,end,paid))?;
                if changed!=1 {audit(&tx,sub,"upgrade_requires_review",id)?;}
            }else{
                grant(&tx,sub,field(o,"plan")?,1,id)?
            }
            audit(&tx,sub,"paid",id)?;
        }
    }
    tx.commit()?;
    Ok(())
}
pub fn reconcile(db: &Shared) -> Result<()> {
    let list = {
        let d = db.lock().unwrap();
        let list = rows(
            &d.sql,
            "SELECT id AS order_id,sub,plan,amount_fen,upgrade_until FROM orders WHERE (state='pending' AND checked_at<=unixepoch()-10) OR (state='paid' AND checked_at<=unixepoch()-300 AND (paid_at>unixepoch()-15552000 OR EXISTS(SELECT 1 FROM periods p WHERE (p.source=orders.id OR p.upgrade_id=orders.id) AND p.until>unixepoch()))) ORDER BY checked_at LIMIT 40",
            [],
        )?;
        for o in list.as_array().unwrap() {
            d.sql.execute(
                "UPDATE orders SET checked_at=unixepoch() WHERE id=?",
                [field(o, "order_id")?],
            )?;
        }
        list
    };
    for o in list.as_array().unwrap() {
        if let Ok(r) = platform("order-status", o) {
            if r["state"] != "pending" && settle(&db.lock().unwrap().sql, o, &r).is_err() {
                eprintln!("order receipt rejected");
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
    let o = json!({"order_id":"k","plan":"direct","sub":"n","amount_fen":2400,"state":"paid","paid_at":now()});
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
    let refund =
        json!({"order_id":"k","plan":"direct","sub":"n","amount_fen":2400,"state":"refunded"});
    settle(c, &o, &refund)?;
    settle(c, &o, &refund)?;
    settle(c, &o, &o)?;
    ensure!(
        c.query_row(
            "SELECT count(*) FROM periods WHERE source='k' AND until>unixepoch()",
            [],
            |r| r.get::<_, i64>(0)
        )? == 0
    );
    ensure!(month(c, 1706659200, 1)? == 1709164800);
    Ok(())
}

#[test]
fn late_upgrade_and_refund() -> Result<()> {
    let d = Db::new(
        Connection::open_in_memory()?,
        String::new(),
        String::new(),
        String::new(),
    )?;
    let c = &d.sql;
    let t = now() as i64;
    for (user, end) in [("late", t - 30), ("current", t + 600)] {
        c.execute(
            "INSERT INTO periods(sub,plan,start,until,source) VALUES(?,'direct',?,?, 'gift')",
            (user, t - 1000, end),
        )?;
        c.execute("INSERT INTO orders(id,sub,plan,amount_fen,state,created,upgrade_until) VALUES(?,?,'relay',100,'pending',?,?)",(user,user,t-800,end))?;
        let o = json!({"order_id":user,"sub":user,"plan":"relay","amount_fen":100,"state":"paid","paid_at":t-300});
        settle(c, &o, &o)?;
        ensure!(allows(c, user, "relay").is_ok() == (end > t));
        let mut r = o.clone();
        r["state"] = json!("refunded");
        settle(c, &o, &r)?;
        ensure!(
            allows(c, user, "relay").is_err() && allows(c, user, "direct").is_ok() == (end > t)
        );
    }
    Ok(())
}
