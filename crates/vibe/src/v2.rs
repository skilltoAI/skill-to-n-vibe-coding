use super::*;
pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS bindings_v2(ref TEXT PRIMARY KEY,g TEXT,peer TEXT,project TEXT,workspace TEXT,member TEXT,chief TEXT,native TEXT,fingerprint TEXT);
CREATE INDEX IF NOT EXISTS by_native_v2 ON bindings_v2(native);
CREATE TABLE IF NOT EXISTS deliveries_v2(task TEXT PRIMARY KEY,ref TEXT,dispatch TEXT UNIQUE,phase TEXT,turn TEXT,decision TEXT,target TEXT,deadline INTEGER,version INTEGER DEFAULT 1);
CREATE INDEX IF NOT EXISTS deliveries_ref ON deliveries_v2(ref);")?;
    Ok(())
}
fn key(a: &V, k: &str) -> Result<String> {
    let s = field(a, k)?;
    ensure!(!s.trim().is_empty() && s.len() <= 256, "INVALID_ARGUMENT");
    Ok(s.into())
}
pub(super) fn request(g: &str, peer: &str, id: &str) -> String {
    opaque(g, &json!(["v2", peer, id]).to_string())
}
pub(super) fn bind(
    db: &Connection,
    g: &str,
    peer: &str,
    project: &str,
    a: &V,
    native: Option<&str>,
    open: bool,
) -> Result<V> {
    let mode = field(a, "mode")?;
    if mode == "inspect" && !open {
        return Ok(
            json!({"identityKey":opaque(peer,&json!([a["toolId"],native.context("INVALID_ARGUMENT")?]).to_string())}),
        );
    }
    let w = key(a, "workspaceId")?;
    let m = key(a, "memberId")?;
    ensure!(
        if open {
            mode == "independent" && native.is_none()
        } else {
            native.is_some()
                && (mode == "existing" || mode == "shared" && a["confirmShared"] == true)
        },
        "INVALID_ARGUMENT"
    );
    let r = request(g, peer, &key(a, "requestId")?);
    let fp = hash(&json!([project, w, m, a["chiefMemberId"], mode, native]).to_string());
    if let Some((old, n)) = db
        .query_row(
            "SELECT fingerprint,native FROM bindings_v2 WHERE ref=?",
            [&r],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?
    {
        ensure!(old == fp, "IDEMPOTENCY_CONFLICT");
        return Ok(
            json!({"sessionRef":r,"sessionRevision":1,"pending":n.is_none(),"sessionId":n.map(|s|opaque(g,&s))}),
        );
    }
    if mode == "existing" {
        ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM bindings_v2 WHERE native=? AND (workspace<>? OR peer<>? OR member<>?))",params![native,w,peer,m],|r|r.get::<_,bool>(0))?,"SESSION_CONFLICT")
    }
    db.execute(
        "INSERT INTO bindings_v2 VALUES(?,?,?,?,?,?,?,?,?)",
        params![
            r,
            g,
            peer,
            project,
            w,
            m,
            a["chiefMemberId"].as_str().unwrap_or(""),
            native,
            fp
        ],
    )?;
    Ok(json!({"sessionRef":r,"sessionRevision":1,"pending":open,"sessionId":a["sessionId"]}))
}
pub(super) fn resolve(
    db: &Connection,
    g: &str,
    peer: &str,
    project: &str,
    a: &V,
) -> Result<Option<String>> {
    ensure!(a["sessionRevision"] == 1, "VERSION_CONFLICT");
    db.query_row("SELECT native FROM bindings_v2 WHERE ref=? AND g=? AND peer=? AND project=? AND workspace=? AND member=?",params![key(a,"sessionRef")?,g,peer,project,key(a,"workspaceId")?,key(a,"memberId")?],|r|r.get(0)).optional()?.context("PERMISSION_DENIED")
}
fn millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
pub(super) fn accept(
    db: &Connection,
    g: &str,
    peer: &str,
    id: &str,
    a: &V,
    native: Option<&str>,
) -> Result<()> {
    let dispatch = request(g, peer, &key(a, "dispatchId")?);
    ensure!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM deliveries_v2 WHERE dispatch=?)",
            [&dispatch],
            |r| r.get::<_, bool>(0)
        )?,
        "IDEMPOTENCY_CONFLICT"
    );
    let rf = key(a, "sessionRef")?;
    let intent = a["intent"].as_str().unwrap_or("message");
    ensure!(
        matches!(intent, "message" | "mention" | "enqueue"),
        "UNSUPPORTED"
    );
    ensure!(
        a["attachmentRefs"].is_null() || a["attachmentRefs"] == json!([]),
        "UNSUPPORTED"
    );
    if let Some(from) = a["fromMemberId"].as_str() {
        ensure!(a["memberId"]!=from&&!db.query_row("SELECT EXISTS(SELECT 1 FROM bindings_v2 WHERE peer=? AND workspace=? AND member=? AND native=?)",params![peer,key(a,"workspaceId")?,from,native],|r|r.get::<_,bool>(0))?,"SELF_DISPATCH");
    }
    let active=db.query_row("SELECT d.turn,b.workspace,b.peer,t.g FROM tasks t LEFT JOIN deliveries_v2 d ON t.id=d.task LEFT JOIN bindings_v2 b ON b.ref=d.ref WHERE t.id<>? AND (t.native=? OR d.ref=?) AND t.state IN ('queued','running','unknown') ORDER BY t.rowid LIMIT 1",params![id,native,rf],|r|Ok((r.get::<_,Option<String>>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,String>(3)?))).optional()?;
    let mut event = json!({"type":"state","state":"accepted"});
    let mut phase = "accepted";
    let mut deadline = 0;
    if let Some((turn, w, p, grant)) = active {
        phase = "queued";
        if intent == "mention" && a.get("reasoningEffort").is_none() && a.get("skillName").is_none() && a.get("toolName").is_none() && a.get("executionMode").is_none()
            && grant == g
            && p.as_deref() == Some(peer)
            && w.as_deref() == a["workspaceId"].as_str()
            && turn.is_some()
        {
            phase = "awaiting_decision";
            deadline = millis() + 10000;
            event["decisionId"] = json!(network::nonce());
            event["targetTurnId"] = json!(turn);
            event["remainingMs"] = json!(10000);
        }
        event["state"] = json!(phase);
    }
    db.execute("INSERT INTO deliveries_v2(task,ref,dispatch,phase,decision,target,deadline) VALUES(?,?,?,?,?,?,?)",params![id,rf,dispatch,phase,event["decisionId"].as_str(),event["targetTurnId"].as_str(),deadline])?;
    Host::record(db, id, event)
}
pub(super) fn phase(db: &Connection, id: &str, name: &str) -> Result<()> {
    db.execute(
        "UPDATE deliveries_v2 SET phase=?,version=version+1 WHERE task=?",
        params![name, id],
    )?;
    Host::record(db, id, json!({"type":"progress","stage":name}))
}
pub(super) fn annotate(db: &Connection, id: &str, res: &mut V) -> Result<()> {
    if let Some((phase, turn, decision, target, deadline)) = db
        .query_row(
            "SELECT phase,turn,decision,target,deadline FROM deliveries_v2 WHERE task=?",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            },
        )
        .optional()?
    {
        res["phase"] = json!(phase);
        res["turnId"] = json!(turn);
        if res["state"] == "queued" && matches!(phase.as_str(), "accepted" | "awaiting_decision") {
            res["state"] = json!(phase);
        }
        if res["state"] == "awaiting_decision" {
            res["decisionId"] = json!(decision);
            res["targetTurnId"] = json!(target);
            res["remainingMs"] = json!((deadline - millis()).max(0));
        }
        res["seq"] = json!(db.query_row(
            "SELECT max(seq) FROM events WHERE task=?",
            [id],
            |r| r.get::<_, i64>(0)
        )?);
    }
    Ok(())
}

fn enqueue(db: &Connection, id: &str, reason: &str) -> Result<()> {
    ensure!(db.execute("UPDATE deliveries_v2 SET phase='queued',version=version+1 WHERE task=? AND phase='awaiting_decision'",[id])?==1,"DECISION_STALE");
    Host::record(
        db,
        id,
        json!({"type":"state","state":"queued","reason":reason}),
    )
}
pub(super) enum Ready {
    Turn(Option<String>),
    Correction(String),
}
pub(super) struct Correction {
    pub id: String,
    pub prompt: String,
    pub reply: tokio::sync::oneshot::Sender<bool>,
}
pub(super) async fn correct(h: &Host, id: &str, target: &str, prompt: &str) -> Result<()> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let s = h.state.lock().unwrap();
        let sender = s.steering.get(target).context("DECISION_STALE")?;
        sender
            .try_send(Correction {
                id: id.into(),
                prompt: prompt.into(),
                reply: tx,
            })
            .map_err(|_| anyhow::anyhow!("DECISION_STALE"))?;
    }
    let accepted = tokio::time::timeout(Duration::from_secs(25), rx)
        .await
        .context("SUBMISSION_UNKNOWN")?
        .context("SUBMISSION_UNKNOWN")?;
    ensure!(accepted, "STEER_REJECTED");
    h.emit(id, json!({"type":"progress","stage":"steer_accepted"}))
}
pub(super) async fn wait(h: &Host, id: &str, mut native: Option<String>) -> Result<Ready> {
    let start = tokio::time::Instant::now();
    loop {
        {
            let s = h.state.lock().unwrap();
            ensure!(s.jobs.contains_key(id), "AUTH_CHANGED");
            let db = &s.db;
            let (rf,status,n,g)=db.query_row("SELECT d.ref,d.phase,b.native,b.g FROM deliveries_v2 d JOIN bindings_v2 b ON b.ref=d.ref WHERE d.task=?",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,String>(3)?)))?;
            if n.is_some() {
                native = n
            }
            if status == "steer_requested" {
                let target =
                    db.query_row("SELECT target FROM deliveries_v2 WHERE task=?", [id], |r| {
                        r.get::<_, String>(0)
                    })?;
                return Ok(Ready::Correction(target));
            }
            if status == "awaiting_decision"
                && (start.elapsed() >= Duration::from_secs(10)
                    || db.query_row(
                        "SELECT deadline FROM deliveries_v2 WHERE task=?",
                        [id],
                        |r| r.get::<_, i64>(0),
                    )? <= millis())
            {
                enqueue(db, id, "CHIEF_TIMEOUT")?;
            }
            if status!="awaiting_decision"&&!db.query_row("SELECT EXISTS(SELECT 1 FROM tasks t LEFT JOIN deliveries_v2 d ON d.task=t.id WHERE t.rowid<(SELECT rowid FROM tasks WHERE id=?) AND (d.ref=? OR t.native=?) AND t.state IN ('queued','running','unknown'))",params![id,rf,native],|r|r.get::<_,bool>(0))?{
 db.execute("UPDATE tasks SET native=? WHERE id=?",params![native,id])?;
 if let Some(n)=native.as_deref(){super::directory::remember(db,id,n)?;}
 manage::task_visible(db,&g,id)?;
 phase(db,id,"preparing")?;
 return Ok(Ready::Turn(native))
 }
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}
pub(super) fn control(h: &Host, g: &str, peer: &str, op: &str, a: &V) -> Result<V> {
    let mut s = h.state.lock().unwrap();
    let rf = key(a, "sessionRef")?;
    let (member, chief) =
        s.db.query_row(
            "SELECT member,chief FROM bindings_v2 WHERE ref=? AND g=? AND peer=? AND workspace=?",
            params![rf, g, peer, key(a, "workspaceId")?],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
        .context("PERMISSION_DENIED")?;
    let mut items = vec![];
    let mut version = 0i64;
    {
        let mut stmt=s.db.prepare("SELECT t.id,d.version FROM deliveries_v2 d JOIN tasks t ON d.task=t.id WHERE d.ref=? AND t.state='queued' AND d.phase IN ('awaiting_decision','queued') ORDER BY t.rowid")?;
        for row in stmt.query_map([&rf], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (id, v) = row?;
            manage::task_visible(&s.db, g, &id)?;
            let mut item = json!({"taskId":id,"state":"queued"});
            annotate(&s.db, &id, &mut item)?;
            version += v;
            items.push(item)
        }
    }
    let rev = i64::from_str_radix(
        &hash(
            &json!([
                version,
                items.iter().map(|i| &i["taskId"]).collect::<Vec<_>>()
            ])
            .to_string(),
        )[..12],
        16,
    )?;
    if op == "queue" && a["action"] == "list" {
        return Ok(json!({"items":items,"queueRevision":rev}));
    }
    let id = key(a, "taskId")?;
    let _ = key(a, "requestId")?;
    let item = items
        .iter()
        .find(|i| i["taskId"] == id)
        .context("DECISION_STALE")?;
    if op == "decide" {
        ensure!(
            a["memberId"] == member
                && !chief.is_empty()
                && a["chiefMemberId"] == chief
                && a["sessionRevision"] == 1,
            "PERMISSION_DENIED"
        );
        ensure!(
            item["state"] == "awaiting_decision"
                && item["remainingMs"] != 0
                && a["decisionId"] == item["decisionId"]
                && a["targetTurnId"] == item["targetTurnId"],
            "DECISION_STALE"
        );
        if a["action"] == "steer" {
            let target=s.db.query_row("SELECT t.id FROM tasks t JOIN deliveries_v2 d ON t.id=d.task WHERE d.ref=? AND d.turn=? AND t.state='running'",params![rf,key(a,"targetTurnId")?],|r|r.get::<_,String>(0)).optional()?.context("DECISION_STALE")?;
            ensure!(s.steering.contains_key(&target), "DECISION_STALE");
            ensure!(s.db.execute("UPDATE deliveries_v2 SET phase='steer_requested',target=?,version=version+1 WHERE task=? AND phase='awaiting_decision' AND deadline>?",params![target,id,millis()])?==1,"DECISION_STALE");
            Host::record(
                &s.db,
                &id,
                json!({"type":"progress","stage":"steer_requested"}),
            )?;
        } else {
            ensure!(a["action"] == "enqueue", "UNSUPPORTED");
            enqueue(&s.db, &id, "CHIEF_ENQUEUE")?;
        }
    } else {
        ensure!(
            a["action"] == "withdraw" && a["queueRevision"] == rev,
            "VERSION_CONFLICT"
        );
        if let Some(job) = s.jobs.remove(&id) {
            job.abort();
        }
        Host::transition(&mut s, &id, "cancelled", None)?;
    }
    drop(s);
    h.task(g, "status", &json!({"taskId":id}))
}
