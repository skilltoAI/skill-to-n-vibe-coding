//! Provider-side Vibe authorization. Scope is supplied by the authenticated ticket owner only.
pub mod acp;
pub mod claude;
pub mod codex;

pub fn effort_levels(rows:&V,key:&str)->Vec<String>{
    let mut out=Vec::new();
    for row in list(rows) {
        let Some(level)=(if key.is_empty(){row}else{&row[key]}).as_str() else {continue};
        if !level.is_empty() && level.len()<=48 && level.bytes().all(|b|b.is_ascii_alphanumeric() || b"_-".contains(&b)) && !out.iter().any(|x|x==level){
            out.push(level.to_owned());
        }
    }
    out
}
fn selected_effort(model:&V,a:&V)->Result<Option<String>>{
    let Some(value)=a.get("reasoningEffort") else{return Ok(None)};
    let level=value.as_str().context("INVALID_ARGUMENT")?;
    ensure!(model["capabilities"]==json!(["text"]) &&
        effort_levels(&model["supportedReasoningEfforts"],"").iter().any(|x|x==level),"UNSUPPORTED");
    Ok(Some(level.to_owned()))
}
#[test]
fn reasoning_is_per_model(){
    let levels=effort_levels(&json!([{"reasoningEffort":"xhigh"},{"reasoningEffort":"xhigh"},{"reasoningEffort":"bad value"}]),"reasoningEffort");
    assert_eq!(levels,["xhigh"]);
    let m=json!({"capabilities":["text"],"supportedReasoningEfforts":levels});
    assert_eq!(selected_effort(&m,&json!({})).unwrap(),None);
    assert_eq!(selected_effort(&m,&json!({"reasoningEffort":"xhigh"})).unwrap().as_deref(),Some("xhigh"));
    assert!(selected_effort(&m,&json!({"reasoningEffort":"max"})).is_err());
    assert!(selected_effort(&V::Null,&json!({"reasoningEffort":"high"})).is_err());
}
mod manage;
mod native_image;
mod preapproval;
mod directory;
mod v2;
pub use manage::canonical_dir;

// Only stable public codes may cross the provider boundary.
fn public_failure(error: &anyhow::Error) -> &'static str {
    match error.to_string().as_str() {
        "CLAUDE_ISOLATION_UNVERIFIED" => "CLAUDE_ISOLATION_UNVERIFIED",
        "CLAUDE_PLUGINS_ACTIVE" => "CLAUDE_PLUGINS_ACTIVE",
        "CLAUDE_TOOLS_ACTIVE" => "CLAUDE_TOOLS_ACTIVE",
        "CLAUDE_MCP_ACTIVE" => "CLAUDE_MCP_ACTIVE",
        "STEER_REJECTED" => "STEER_REJECTED",
        "DECISION_STALE" => "DECISION_STALE",
        "EXTERNAL_BUSY" => "EXTERNAL_BUSY",
        "APPROVAL_TIMEOUT" => "APPROVAL_TIMEOUT",
        "APPROVAL_DENIED" => "APPROVAL_DENIED",
        "PROJECT_DIRECTORY_BLOCKED" => "PROJECT_DIRECTORY_BLOCKED",
        "CODEX_INIT_TIMEOUT" => "CODEX_INIT_TIMEOUT",
        "CODEX_ACCOUNT_TIMEOUT" => "CODEX_ACCOUNT_TIMEOUT",
        "CODEX_CONFIG_TIMEOUT" => "CODEX_CONFIG_TIMEOUT",
        "CODEX_RESUME_TIMEOUT" => "CODEX_RESUME_TIMEOUT",
        "CODEX_START_TIMEOUT" => "CODEX_START_TIMEOUT",
        "TOOL_UNAVAILABLE" => "TOOL_UNAVAILABLE",
        "TOOL_NOT_CALLED" => "TOOL_NOT_CALLED",
        "SKILL_UNAVAILABLE" => "SKILL_UNAVAILABLE",
        "LOGIN_REQUIRED" => "LOGIN_REQUIRED",
        "UNSUPPORTED" => "UNSUPPORTED",
        "PERMISSION_DENIED" => "PERMISSION_DENIED",
        "RESPONSE_TOO_LARGE" => "RESPONSE_TOO_LARGE",
        _ => "PROVIDER_FAILED",
    }
}

fn model_in_project(model: &V, project_id: &str) -> bool {
    match model.get("projectIds") {
        None => model["temporary"] != true,
        Some(ids) => {
            list(ids).iter().any(|id| id == project_id)
                && (model["temporary"] != true
                    || model["expiresAt"]
                        .as_u64()
                        .is_some_and(|t| t > now() * 1000))
        }
    }
}
fn supported_model(tool: &str, m: &V) -> bool {
    native_image::allowed(tool, m)
        || (m["id"] != native_image::ID
            && m["mode"] != "media"
            && list(&m["capabilities"]).iter().all(|c| c == "text"))
}
#[cfg(test)]
mod manage_tests;
#[cfg(test)]
mod tests;
use anyhow::{Context, Result, bail, ensure};
use network::{hash, now};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value as V, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::task::AbortHandle;

fn field<'a>(v: &'a V, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .context("INVALID_ARGUMENT")
}
fn list(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn page(mut rows: Vec<V>, a: &V, sorted: bool) -> Result<V> {
    if sorted {
        rows.sort_by_key(|v| std::cmp::Reverse(v["updatedAt"].as_i64().unwrap_or_default()));
    }
    if let Some(q) = a["query"].as_str() {
        let q = q.to_lowercase();
        rows.retain(|v| {
            ["name", "title", "path"]
                .iter()
                .filter_map(|k| v[*k].as_str())
                .any(|s| s.to_lowercase().contains(&q))
        });
    }
    let offset = a["cursor"]
        .as_str()
        .unwrap_or("0")
        .parse::<usize>()
        .context("INVALID_ARGUMENT")?;
    let end = offset.saturating_add(5);
    let next = (end < rows.len()).then(|| end.to_string());
    Ok(json!({"items":rows.into_iter().skip(offset).take(5).collect::<Vec<_>>(),"nextCursor":next}))
}
pub fn project_id(grant: &str, tool: &str, path: &str) -> String {
    opaque(grant, &project_key(tool, path))
}
fn project_key(tool: &str, path: &str) -> String {
    if tool == "codex" {
        path.to_owned()
    } else {
        format!("tool:{tool}:{path}")
    }
}
fn opaque(grant: &str, s: &str) -> String {
    hash(&format!("{grant}/{s}"))
}
struct State {
    steering: HashMap<String, tokio::sync::mpsc::Sender<v2::Correction>>,
    db: Connection,
    notice: Option<V>,
    jobs: HashMap<String, AbortHandle>,
    revoked: HashSet<String>,
    reviews: HashMap<String, (String, V, tokio::sync::oneshot::Sender<bool>)>,
}
pub struct Host {
    pool: Mutex<HashMap<String, (tokio::time::Instant, codex::Rpc, V)>>,
    state: Mutex<State>,
    gate: tokio::sync::RwLock<()>,
    protocol: tokio::sync::OnceCell<HashSet<String>>,
    exe: PathBuf,
    claude: Option<claude::Adapter>,
}
const LIVE: &str = "state in ('queued','running')";
impl Host {
    pub fn open(path: &Path, exe: PathBuf) -> Result<Arc<Self>> {
        Self::with_adapter(path, exe, None)
    }
    pub fn with_adapter(
        path: &Path,
        exe: PathBuf,
        claude: Option<claude::Adapter>,
    ) -> Result<Arc<Self>> {
        let db = Connection::open(path)?;
        db.execute_batch("PRAGMA secure_delete=ON;
            BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS tasks(id TEXT PRIMARY KEY,g TEXT,project TEXT,native TEXT,stamp INTEGER,fp TEXT,state TEXT);
            CREATE TABLE IF NOT EXISTS receipts(task TEXT PRIMARY KEY,accepted INTEGER,request TEXT);
            CREATE TABLE IF NOT EXISTS task_actor(task TEXT PRIMARY KEY,actor TEXT);
            CREATE INDEX IF NOT EXISTS by_scope ON tasks(g,project,native);
            CREATE TABLE IF NOT EXISTS native_images(task TEXT PRIMARY KEY,aid TEXT,content BLOB);
            CREATE TABLE IF NOT EXISTS events(task TEXT,seq INTEGER,body TEXT,PRIMARY KEY(task,seq));
            INSERT INTO events SELECT id,1+coalesce((SELECT max(seq) FROM events WHERE task=id),0),'{\"type\":\"state\",\"state\":\"unknown\"}' FROM tasks WHERE state in ('queued','running');
            UPDATE tasks SET state='unknown' WHERE state in ('queued','running');
            COMMIT;")?;
        manage::init(&db)?;
        directory::init(&db)?;
        v2::init(&db)?;
        preapproval::init(&db)?;
        Ok(Arc::new(Self {
            pool: Default::default(),
            gate: Default::default(),
            protocol: Default::default(),
            state: Mutex::new(State {
                db,
                notice: None,
                jobs: HashMap::new(),
                steering: Default::default(),
                revoked: HashSet::new(),
                reviews: HashMap::new(),
            }),
            exe,
            claude,
        }))
    }
    async fn review(&self, id: &str, mut detail: V) -> Result<()> {
        let token = network::nonce();
        detail["token"] = json!(token);
        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            let mut s = self.state.lock().unwrap();
            ensure!(s.jobs.contains_key(id), "AUTH_CHANGED");
            Self::record(
                &s.db,
                id,
                json!({"type":"progress","stage":"awaiting_approval"}),
            )?;
            s.reviews.insert(id.to_owned(), (token, detail, tx));
        }
        let decision = tokio::time::timeout(Duration::from_secs(90), rx).await;
        let approved = matches!(decision, Ok(Ok(true)));
        let mut s = self.state.lock().unwrap();
        s.reviews.remove(id);
        ensure!(s.jobs.contains_key(id), "AUTH_CHANGED");
        Self::record(
            &s.db,
            id,
            json!({"type":"progress","stage":if approved{"approved"}else{"denied"}}),
        )?;
        if decision.is_err() {
            bail!("APPROVAL_TIMEOUT")
        }
        ensure!(approved, "APPROVAL_DENIED");
        Ok(())
    }
    pub fn isolation_notice(&self) -> Option<V> {
        self.state.lock().unwrap().notice.clone()
    }
    pub fn pending(&self) -> Vec<V> {
        self.state
            .lock()
            .unwrap()
            .reviews
            .values()
            .map(|(_, v, _)| v.clone())
            .collect()
    }
    pub fn decide(&self, token: &str, allow: bool) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        let key = s
            .reviews
            .iter()
            .find(|(_, r)| r.0 == token)
            .map(|(k, _)| k.clone())
            .context("AUTH_CHANGED")?;
        let (_, _, sender) = s.reviews.remove(&key).context("AUTH_CHANGED")?;
        sender
            .send(allow)
            .map_err(|_| anyhow::anyhow!("AUTH_CHANGED"))
    }
    pub fn shutdown(&self) {
        self.pool.lock().unwrap().clear();
        let mut s = self.state.lock().unwrap();
        s.reviews.clear();
        let jobs = std::mem::take(&mut s.jobs);
        for (id, job) in jobs {
            job.abort();
            let _ = Self::transition(&mut s, &id, "unknown", None);
        }
    }
    pub fn disconnect(&self, g: &str, peer: &str) -> Result<()> {
        self.pool.lock().unwrap().clear();
        let mut s = self.state.lock().unwrap();
        let ids=s.db.prepare("SELECT id FROM tasks JOIN task_actor ON task=id WHERE g=? AND actor=? AND state IN ('queued','running')")?.query_map(params![g,peer],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            s.reviews.remove(&id);
            if let Some(job) = s.jobs.remove(&id) {
                job.abort();
            }
            Self::transition(&mut s, &id, "unknown", None)?;
        }
        Ok(())
    }
    pub fn revoke(&self, g: &str) -> Result<()> {
        self.pool.lock().unwrap().clear();
        let mut s = self.state.lock().unwrap();
        s.revoked.insert(g.into());
        manage::forget(&s.db, g)?;
        s.db.execute("DELETE FROM directories WHERE g=?",[g])?;
        s.db.execute("DELETE FROM routes WHERE g=?",[g])?;
        let ids =
            s.db.prepare("SELECT id FROM tasks WHERE g=?")?
                .query_map([g], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            s.reviews.remove(&id);
            if let Some(job) = s.jobs.remove(&id) {
                job.abort();
            }
            s.db.execute("DELETE FROM receipts WHERE task=?",[&id])?;
            s.db.execute("DELETE FROM native_images WHERE task=?", [&id])?;
            s.db.execute("DELETE FROM deliveries_v2 WHERE task=?", [&id])?;
            s.db.execute("DELETE FROM task_actor WHERE task=?", [&id])?;
            s.db.execute("DELETE FROM events WHERE task=?", [&id])?;
        }
        s.db.execute("DELETE FROM bindings_v2 WHERE g=?", [g])?;
        s.db.execute("DELETE FROM tasks WHERE g=?", [g])?;
        Ok(())
    }
    fn record(db: &Connection, id: &str, event: V) -> Result<()> {
        let seq = db.query_row(
            "SELECT coalesce(max(seq),0)+1 FROM events WHERE task=?",
            [id],
            |r| r.get::<_, i64>(0),
        )?;
        let body = event.to_string();
        ensure!(
            body.len() < 48 * 1024 && (seq < 8192 || event["type"] == "state"),
            "RESPONSE_TOO_LARGE"
        );
        db.execute("INSERT INTO events VALUES(?,?,?)", params![id, seq, body])?;
        Ok(())
    }
    fn transition(s: &mut State, id: &str, state: &str, native: Option<&str>) -> Result<()> {
        Self::finish(s, id, state, native, None)
    }
    fn finish(
        s: &mut State,
        id: &str,
        state: &str,
        native: Option<&str>,
        code: Option<&str>,
    ) -> Result<()> {
        if state != "running" {
            s.steering.remove(id);
        }
        let tx = s.db.transaction()?;
        ensure!(tx.execute(&format!("UPDATE tasks SET state=?,native=coalesce(?,native),stamp=? WHERE id=? AND {LIVE}"),params![state,native,now() as i64*1000,id])?==1,"AUTH_CHANGED");
        if let Some(n)=native { directory::remember(&tx,id,n)?; }
        let mut event = json!({"type":"state","state":state});
        if let Some(code) = code {
            event["errorCode"] = json!(code);
        }
        Self::record(&tx, id, event)?;
        tx.commit()?;
        Ok(())
    }
    fn started(&self, id: &str, tid: &str) -> Result<()> {
        Self::transition(&mut self.state.lock().unwrap(), id, "running", Some(tid))
    }
    fn emit(&self, id: &str, event: V) -> Result<()> {
        let s = self.state.lock().unwrap();
        ensure!(s.jobs.contains_key(id), "AUTH_CHANGED");
        Self::record(&s.db, id, event)
    }
    fn sessions(&self, g: &str, p: &V, _actions: &V, project: &str) -> Result<Vec<V>> {
        let mut rows = list(&p["sessions"]).to_vec();
        let s = self.state.lock().unwrap();
        let mut q=s.db.prepare("SELECT native,max(stamp) FROM tasks WHERE g=? AND project=? AND native IS NOT NULL GROUP BY native ORDER BY 2 DESC,native")?;
        for r in q.query_map(params![g, project], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })? {
            let (tid, stamp) = r?;
            if let Some(v) = rows.iter_mut().find(|v| v["id"] == tid) {
                v["updatedAt"] = json!(stamp);
            } else {
                rows.push(json!({"id":tid,"updatedAt":stamp,"title":format!("Vibe · {}",&opaque(g,&tid)[..8])}));
            }
        }
        for v in &mut rows {
            v["sessionId"] = json!(opaque(g, field(v, "id")?));
            if let Some(row)=v.as_object_mut(){row.remove("actions");}
        }
        Ok(rows)
    }
    pub async fn wire(self: &Arc<Self>, scope: &V, request: &V) -> V {
        match self
            .handle(
                scope,
                request["op"].as_str().unwrap_or_default(),
                &request["args"],
            )
            .await
        {
            Ok(mut data) => {
                if request["op"]=="projects" && scope["allowNativeSkills"]==true {
                    let effective=self.effective(scope).ok();
                    let mut hidden=Vec::new();
                    if let Some(root)=&effective && let Some(rows)=data["items"].as_array_mut(){
                        for (i,row) in rows.iter_mut().enumerate(){
                            if !row["path"].is_null() || !row["skills"].is_array(){continue}
                            for r in std::iter::once(root).chain(list(&root["extra"])){
                                if r["toolId"]!=row["toolId"]{continue}
                                for p in list(&r["projects"]){
                                    if let (Some(g),Some(t),Some(path))=(root["id"].as_str(),r["toolId"].as_str(),p["path"].as_str())
                                        && row["projectId"]==project_id(g,t,path){
                                        row["path"]=json!(path);hidden.push(i);
                                    }
                                }
                            }
                        }
                    }
                    agent_page(Some(&self.exe),self.claude.as_ref(),&mut data).await;
                    for i in hidden {data["items"][i]["path"]=V::Null;}
                    fit_project_page(&mut data,&request["args"]);
                    if scope["id"].as_str().is_some_and(|g|self.state.lock().unwrap().revoked.contains(g)){
                        return json!({"error":"AUTH_CHANGED"});
                    }
                }
                json!({"data":data})
            },
            Err(e) => {
                let code=manage::safe_code(&e);
                if !matches!(request["op"].as_str(),Some("create"|"dispatch")){return json!({"error":code});}
                let rejected=matches!(code.as_str(),"OWNER_AUTO_REQUIRED"|"INVALID_ARGUMENT"|"VERSION_CONFLICT"|"SESSION_BUSY"|"SESSION_CONFLICT"|"SELF_DISPATCH"|"UNSUPPORTED"|"UPGRADE_REQUIRED"|"IDEMPOTENCY_CONFLICT"|"PERMISSION_DENIED");
                json!({"error":code,"acceptance":if rejected{"rejected"}else{"unknown"}})
            },
        }
    }
    pub async fn handle(self: &Arc<Self>, scope: &V, op: &str, a: &V) -> Result<V> {
        let g = field(scope, "id")?;
        ensure!(
            !self.state.lock().unwrap().revoked.contains(g),
            "AUTH_CHANGED"
        );
        if op == "manage" {
            ensure!(
                a["deviceId"] == scope["deviceId"] && a["grantId"] == g && a["revision"] == g,
                "AUTH_CHANGED"
            );
            let _exclusive = self.gate.write().await;
            return self.manage(scope, a).await;
        }
        let _read = self.gate.read().await;
        let resolved = self.effective(scope)?;
        let scope = &resolved;
        // Old single-tool scopes are the first resource of a grant. One QUIC
        // connection and one revision cover all resources selected together.
        let resources = std::iter::once(scope)
            .chain(list(&scope["extra"]).iter())
            .filter(|r| {
                matches!(
                    r["toolId"].as_str(),
                    Some("codex" | "claude" | "antigravity")
                ) && r["mediaVersion"].is_null()
            });
        ensure!(resources.clone().next().is_some(), "UNSUPPORTED");
        let owner_text = preapproval::owner_text(scope);
        let native_skills=scope["allowNativeSkills"]==true;
        if op == "catalog" {
            let methods=self.protocol.get_or_init(||codex::management_methods(&self.exe)).await;
            let tools = resources.clone().map(|r| {
                let tool=r["toolId"].as_str().unwrap_or_default();
                let models=list(&r["models"]).iter().filter(|m|supported_model(tool,m)).map(|m|{
                    let mut v=m.clone();
                    v["source"]=json!("builtin");
                    if let Some(obj)=v.as_object_mut(){obj.remove("textApproval");}
                    if owner_text && preapproval::text_model(tool,m) {
                        v["textApproval"]=json!("owner_auto");
                    }
                    v
                }).collect::<Vec<_>>();
                let codex=tool=="codex";
                let protocol=json!({"version":2,"fastDispatch":codex,"dispatch":codex,"conditionalCreate":tool=="claude","acceptanceEvidence":true,"subscribe":true,"eventStream":true,"queue":codex,"steer":codex && methods.contains("turn/steer") && !list(&r["actions"]).contains(&json!("approval"))});
                json!({"protocol":protocol,"operations":manage::operations(r,methods),"id":tool,"name":r["name"],"models":models,"modelDiscoveryError":r["modelDiscoveryError"],"actions":r["actions"],"projectCount":list(&r["projects"]).len()})
            }).collect::<Vec<_>>();
            let mut union = vec![];
            for r in resources {
                for action in list(&r["actions"]) {
                    if !union.contains(action) {
                        union.push(action.clone())
                    }
                }
            }
            return Ok(
                json!({"catalogRevision":scope["catalogRevision"],"deviceId":scope["deviceId"],"grantId":g,"revision":g,"online":true,"tools":tools,"actions":union}),
            );
        }
        ensure!(
            a["deviceId"] == scope["deviceId"] && a["grantId"] == g && a["revision"] == g,
            "AUTH_CHANGED"
        );
        let permit = &scope["ownerPreapproval"];
        let peer = scope["recipient"].as_str().unwrap_or_default();
        if matches!(
            op,
            "status" | "events" | "cancel" | "artifacts" | "reconcile" | "snapshot" | "subscribe"
        ) {
            let mut id = if let Some(id) = a["taskId"].as_str() {
                id.to_owned()
            } else {
                v2::request(g, peer, field(a, "requestId")?)
            };
            let s = self.state.lock().unwrap();
            if op=="reconcile" && a["taskId"].is_null() && a["toolId"]=="claude" {
                id=opaque(g,&format!("{}/{}",scope["recipient"],field(a,"requestId")?));
            }
            ensure!(!s.db.query_row("SELECT EXISTS(SELECT 1 FROM deliveries_v2 d JOIN bindings_v2 b ON b.ref=d.ref WHERE d.task=? AND (b.peer<>? OR b.g<>?))",params![id,peer,g],|r|r.get::<_,bool>(0))?,"PERMISSION_DENIED");
            if op == "reconcile" {
                ensure!(
                    s.db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM tasks WHERE id=? AND g=?)",
                        params![id, g],
                        |r| r.get::<_, bool>(0)
                    )?,
                    "NOT_FOUND"
                );
            }
        }
        if matches!(op, "reconcile" | "snapshot" | "subscribe") {
            let mut args = a.clone();
            if args["taskId"].is_null() {
                let req=field(a,"requestId")?;
                args["taskId"]=json!(if a["toolId"]=="claude"{opaque(g,&format!("{}/{}",scope["recipient"],req))}else{v2::request(g,peer,req)});
            }
            if args["afterSeq"].is_null() {
                args["afterSeq"] = json!(0);
            }
            if op == "subscribe" {
                drop(_read);
                for _ in 0..60 {
                    let sample = self.task(g, "events", &args)?;
                    if !list(&sample["items"]).is_empty()
                        || matches!(
                            sample["state"].as_str(),
                            Some("completed" | "failed" | "cancelled" | "unknown")
                        )
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
            let mut res = self.task(
                g,
                if op == "reconcile" {
                    "status"
                } else {
                    "events"
                },
                &args,
            )?;
            res["baseSeq"] = res["seq"].clone();
            return Ok(res);
        }
        if matches!(op, "queue" | "decide") {
            return v2::control(self, g, peer, op, a);
        }
        if matches!(op, "status" | "events" | "cancel" | "artifacts") {
            return self.task(g, op, a);
        }
        if op == "projects" {
            let methods=self.protocol.get_or_init(||codex::management_methods(&self.exe)).await;
            let wanted = field(a, "toolId")?;
            let s = self.state.lock().unwrap();
            let mut q =
                s.db.prepare("SELECT project,max(stamp) FROM tasks WHERE g=? GROUP BY project")?;
            let recent = q
                .query_map([g], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                .collect::<rusqlite::Result<HashMap<_, _>>>()?;
            let mut items = Vec::new();
            let mut matched = false;
            for r in resources {
                let tool = field(r, "toolId")?;
                if wanted != "*" && wanted != tool {
                    continue;
                }
                matched = true;
                let paths = list(&r["actions"]).iter().any(|a| a == "path");
                for p in list(&r["projects"]) {
                    let path = field(p, "path")?;
                    let key = project_key(tool, path);
                    let pid = opaque(g, &key);
                    let mut item = json!({
                        "toolId":tool, "projectId":pid,"actions":r["actions"],"operations":manage::operations(r,methods),
                        "name":p["displayName"].as_str().or_else(||Path::new(path).file_name().and_then(|s|s.to_str())).unwrap_or("Project"),
                        "version":p["version"].as_str().unwrap_or("1"),"shared":true,
                        "directoryAvailable":Path::new(path).is_dir(),"desktop":"manual_required",
                        "path":paths.then_some(path),
                        "updatedAt":p["updatedAt"].as_i64().max(recent.get(&key).copied())
                    });
                    if tool == "claude" {
                        let ids = list(&r["models"])
                            .iter()
                            .filter(|m| {
                                m["available"] == true
                                    && supported_model(tool, m)
                                    && model_in_project(m, &pid)
                            })
                            .map(|m| m["id"].clone())
                            .collect::<Vec<_>>();
                        let readonly = ids.is_empty()
                            || !list(&r["actions"])
                                .iter()
                                .any(|a| a == "create" || a == "continue");
                        item["modelIds"] = json!(ids);
                        item["readOnly"] = json!(readonly);
                        item["temporary"] = json!(p["temporary"] == true);
                        item["actions"] = json!(
                            list(&r["actions"])
                                .iter()
                                .filter(|a| !readonly || *a == "titles" || *a == "path")
                                .collect::<Vec<_>>()
                        );
                    }
                    if native_skills && matches!(tool,"codex"|"claude") && item["directoryAvailable"]==true
                        && list(&r["actions"]).iter().any(|x|x=="create" || x=="continue")
                        && list(&r["models"]).iter().any(|m|m["available"]==true && list(&m["capabilities"]).iter().any(|c|c=="text")
                            && model_in_project(m,&pid)) {
                        item["skills"]=json!([]);
                    }
                    items.push(item);
                }
            }
            ensure!(matched, "PERMISSION_DENIED");
            return page(items, a, true);
        }
        let recipient = scope["recipient"].clone();
        let scope = resources
            .into_iter()
            .find(|r| r["toolId"] == a["toolId"])
            .context("PERMISSION_DENIED")?;
        let tool = field(scope, "toolId")?;
        let actions = &scope["actions"];
        let allowed = |what: &str| list(actions).iter().any(|v| v == what);
        let bucket = |path: &str| project_key(tool, path);
        if op == "capabilities" {
            let steer = tool == "codex"
                && !allowed("approval")
                && self
                    .protocol
                    .get_or_init(|| codex::management_methods(&self.exe))
                    .await
                    .contains("turn/steer");
            return Ok(
                json!({"version":2,"subscribe":true,"queue":tool=="codex","steer":steer,"independent":tool=="codex"&&allowed("create"),"precreate":false,"attachments":false,"cancel":true,"dispatch":tool=="codex"}),
            );
        }
        let projects = list(&scope["projects"]);
        let p = projects
            .iter()
            .find(|p| a["projectId"] == opaque(g, &bucket(p["path"].as_str().unwrap_or_default())))
            .context("PERMISSION_DENIED")?;
        let project = bucket(field(p, "path")?);
        let resolved_native=if op=="dispatch" {
            v2::resolve(&self.state.lock().unwrap().db,g,peer,&project,a)?
        }else{None};
        let mut rows = self.routes_for(g,p,&project,a,resolved_native.as_deref(),op=="sessions")?;
        if tool == "codex" {
            self.filter_sessions(g, &project, &mut rows, false, scope)?;
            if matches!(
                op,
                "create" | "history" | "dispatch" | "session_bind" | "session_open"
            ) {
                manage::check_dir(p)?;
            }
        }
        if op == "sessions" {
            ensure!(allowed("titles"), "PERMISSION_DENIED");
            for v in &mut rows {
                let row = v.as_object_mut().context("INVALID_ARGUMENT")?;
                row.remove("id");
                row.remove("offset");
            }
            return page(rows, a, true);
        }
        let v2 = op == "dispatch";
        let native = if v2 {
            let n = resolved_native;
            ensure!(
                n.as_ref()
                    .is_none_or(|s| rows.iter().any(|v| v["id"] == *s)),
                "PERMISSION_DENIED"
            );
            n
        } else if a["sessionId"].is_null() {
            None
        } else {
            let v = rows
                .iter()
                .find(|v| v["sessionId"] == a["sessionId"])
                .context("PERMISSION_DENIED")?;
            Some(field(v, "id")?.to_owned())
        };
        if matches!(op, "session_bind" | "session_open") {
            ensure!(
                tool == "codex"
                    && allowed(if native.is_some() {
                        "continue"
                    } else {
                        "create"
                    }),
                "PERMISSION_DENIED"
            );
            return v2::bind(
                &self.state.lock().unwrap().db,
                g,
                peer,
                &project,
                a,
                native.as_deref(),
                op == "session_open",
            );
        }
        let use_claude = tool == "claude" && self.claude.is_some();
        ensure!(
            tool == "codex" || (use_claude && op == "create"),
            "UNSUPPORTED"
        );
        if op == "history" {
            ensure!(allowed("history"), "PERMISSION_DENIED");
            let rows = tokio::time::timeout(
                Duration::from_secs(15),
                codex::history(
                    &self.exe,
                    &native.context("INVALID_ARGUMENT")?,
                    Path::new(field(p, "path")?),
                ),
            )
            .await??;
            ensure!(
                !self.state.lock().unwrap().revoked.contains(g),
                "AUTH_CHANGED"
            );
            return page(rows, a, false);
        }
        ensure!(v2 || op == "create", "UNSUPPORTED");
        ensure!(
            allowed(if native.is_some() {
                "continue"
            } else {
                "create"
            }),
            "PERMISSION_DENIED"
        );
        let model = field(a, "modelId")?.to_owned();
        let selected = list(&scope["models"])
            .iter()
            .find(|m| m["id"] == model && m["available"] == true && supported_model(tool, m))
            .context("PERMISSION_DENIED")?;
        ensure!(
            model_in_project(selected, field(a, "projectId")?),
            "PERMISSION_DENIED"
        );
        let effort=selected_effort(selected,a)?;
        let image = native_image::allowed(tool, selected);
        let (agent,skill,target)=agent_selection(a,native_skills,tool,selected,image)?;
        ensure!(
            !image || (native.is_none() && allowed("create")),
            "PERMISSION_DENIED"
        );
        let base = selected["baseModelId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let request = field(a, "requestId")?;
        let prompt = field(a, "prompt")?.to_owned();
        ensure!(
            request.len() <= 128 && prompt.len() <= 32768,
            "INVALID_ARGUMENT"
        );
        ensure!(!v2 || !image, "UNSUPPORTED");
        let id = if v2 {
            v2::request(g, peer, request)
        } else if scope["projectWide"] == true {
            opaque(g, &format!("{recipient}/{request}"))
        } else {
            opaque(g, request)
        };
        let cwd = PathBuf::from(field(p, "path")?);
        ensure!(cwd.is_absolute() && cwd.is_dir(), "UNSUPPORTED");
        let kind = if image { "codex-image" } else { tool }.to_owned();
        let fp = if v2 || effort.is_some() || agent || a.get("executionMode").is_some() {
            hash(&a.to_string())
        } else {
            if a["requireOwnerAuto"]==true {
                hash(&json!([model,prompt,native,project,"owner_auto"]).to_string())
            } else {hash(&json!([model, prompt, native, project]).to_string())}
        };
        {
            let mut s = self.state.lock().unwrap();
            ensure!(!s.revoked.contains(g), "AUTH_CHANGED");
            let old =
                s.db.query_row("SELECT fp FROM tasks WHERE id=?", [&id], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?;
            if let Some(old) = old {
                ensure!(old == fp, "IDEMPOTENCY_CONFLICT");
            } else {
                if !v2 && native.is_some() {
                    ensure!(
                        !s.db.query_row(
                            "SELECT EXISTS(SELECT 1 FROM bindings_v2 WHERE native=? AND peer=?)",
                            params![native, peer],
                            |r| r.get::<_, bool>(0)
                        )?,
                        "UPGRADE_REQUIRED"
                    );
                }
                ensure!(s.jobs.len() < 10, "SESSION_BUSY");
                ensure!(v2||!s.db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM tasks WHERE native=? AND ({LIVE} OR state='unknown'))"),[native.as_deref()],|r|r.get::<_,bool>(0))?,"SESSION_BUSY");
                let tx = s.db.transaction()?;
                tx.execute(
                    "INSERT INTO tasks VALUES(?,?,?,?,?,?,'queued')",
                    params![id, g, project, native, now() as i64 * 1000, fp],
                )?;
                tx.execute(
                    "INSERT INTO task_actor VALUES(?,?)",
                    params![id, recipient.as_str().unwrap_or_default()],
                )?;
                if v2 {
                    v2::accept(&tx, g, peer, &id, a, native.as_deref())?;
                } else {
                    Self::record(&tx, &id, json!({"type":"state","state":"queued"}))?;
                }
                let automatic = owner_text
                    && use_claude
                    && !image
                    && op == "create"
                    && preapproval::text_model(tool, selected)
                    && (agent || preapproval::plain(a));
                ensure!(a["requireOwnerAuto"].is_null() || a["requireOwnerAuto"] == false || automatic, "OWNER_AUTO_REQUIRED");
                tx.execute("INSERT INTO receipts VALUES(?,unixepoch()*1000,?)",params![id,request])?;
                if automatic {
                    Self::record(
                        &tx,
                        &id,
                        json!({"type":"progress","stage":"approved","source":"owner_auto"}),
                    )?;
                }
                let preapproved = automatic
                    || use_claude && effort.is_none()
                        && selected["scope"] == "owner-native-projects"
                        && preapproval::consume(
                            &tx,
                            permit,
                            peer,
                            g,
                            &id,
                            &cwd,
                            &model,
                            &prompt,
                            native.as_deref(),
                        )?;
                tx.commit()?;
                let review = !agent && !preapproved && (image || use_claude || allowed("approval"));
                let persist = allowed("continue") && use_claude;
                let h = self.clone();
                let key = id.clone();
                let steering = v2
                    && !review
                    && self
                        .protocol
                        .get()
                        .is_some_and(|p| p.contains("turn/steer"));
                let job = tokio::spawn(async move {
                    let result = tokio::time::timeout(Duration::from_secs(300), async {
                        let native=if v2{
                          match v2::wait(&h,&key,native).await?{
                              v2::Ready::Turn(n)=>n,
                              v2::Ready::Correction(target)=>{
                                  ensure!(steering,"UNSUPPORTED");
                                  return v2::correct(&h,&key,&target,&prompt).await;
                              }
                          }
                        }else{native};
                        if review {
                            h.review(&key,json!({"recipient":recipient,"model":model,"cwd":cwd,"prompt":prompt,"reasoningEffort":effort,"resuming":native.is_some(),"kind":kind})).await?;
                        }
                        if image {
                            codex::generate(&h,&key,&h.exe,&base,&prompt).await
                        } else if use_claude {
                            h.claude
                                .as_ref()
                                .context("UNSUPPORTED")?
                                .run(&h, &key, &cwd, &model, &prompt,native,persist,effort.as_deref(),agent,skill.as_deref(),target.as_deref())
                                .await
                        } else {
                            codex::run(&h, &key, &h.exe, &cwd, &model, &prompt, native, effort.as_deref(),skill.as_deref(),agent,target.as_deref()).await
                        }
                    })
                    .await;
                    let (state, code) = match result {
                        Ok(Ok(())) => ("completed", None),
                        Ok(Err(e)) if e.to_string() == "SUBMISSION_UNKNOWN" => {
                            ("unknown", Some("SUBMISSION_UNKNOWN"))
                        }
                        Ok(Err(e)) => ("failed", Some(public_failure(&e))),
                        Err(_) => ("unknown", Some("TASK_TIMEOUT")),
                    };
                    let mut s = h.state.lock().unwrap();
                    s.reviews.remove(&key);
                    s.steering.remove(&key);
                    if s.jobs.remove(&key).is_some() {
                        let _ = Host::finish(&mut s, &key, state, None, code);
                    }
                });
                s.jobs.insert(id.clone(), job.abort_handle());
            }
        }
        let mut result = self.task(g, "status", &json!({"taskId":id})).context("OUTCOME_UNKNOWN")?;
        if v2 {
            result["dispatchId"] = a["dispatchId"].clone();
        }
        Ok(result)
    }
    fn task(&self, g: &str, op: &str, a: &V) -> Result<V> {
        let id = field(a, "taskId")?;
        let mut s = self.state.lock().unwrap();
        let (mut state, tid) =
            s.db.query_row(
                "SELECT state,native FROM tasks WHERE id=? AND g=?",
                params![id, g],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .context("PERMISSION_DENIED")?;
        manage::task_visible(&s.db, g, id)?;
        if op == "cancel"
            && let Some(job) = s.jobs.remove(id)
        {
            job.abort();
            s.reviews.remove(id);
            let uncertain=s.db.query_row("SELECT EXISTS(SELECT 1 FROM deliveries_v2 WHERE task=? AND phase IN ('submitting','submitted'))",[id],|r|r.get::<_,bool>(0))?;
            state = if uncertain { "unknown" } else { "cancelled" }.into();
            Self::transition(&mut s, id, &state, None)?;
        }
        let mut result = json!({"taskId":id,"state":state,"sessionId":tid.map(|s|opaque(g,&s))});
        if matches!(state.as_str(), "failed" | "unknown") {
            let code:Option<String> = s.db.query_row("SELECT json_extract(body,'$.errorCode') FROM events WHERE task=? ORDER BY seq DESC LIMIT 1",[id],|r|r.get(0)).optional()?.flatten();
            if let Some(code) = code {
                result["errorCode"] = json!(code);
            }
        }
        if let Some((at,request))=s.db.query_row("SELECT accepted,request FROM receipts WHERE task=?",[id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()? {
            result["acceptance"]=json!("accepted");
            result["acceptedAt"]=json!(at);
            result["requestId"]=json!(request);
            result["seq"]=json!(s.db.query_row("SELECT coalesce(max(seq),0) FROM events WHERE task=?",[id],|r|r.get::<_,i64>(0))?);
        }
        v2::annotate(&s.db, id, &mut result)?;
        if op == "events" {
            let after = a["afterSeq"]
                .as_i64()
                .filter(|n| *n >= 0)
                .context("INVALID_ARGUMENT")?;
            let mut rows = vec![];
            let mut total = 0;
            let mut more = false;
            let mut q = s.db.prepare(
                "SELECT seq,body FROM events WHERE task=? AND seq>? ORDER BY seq LIMIT 65",
            )?;
            for r in q.query_map(params![id, after], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })? {
                let (seq, body) = r?;
                total += body.len();
                if total > 96000 || rows.len() == 64 {
                    more = true;
                    break;
                }
                let mut v: V = serde_json::from_str(&body)?;
                v["seq"] = json!(seq);
                rows.push(v);
            }
            result["items"] = json!(rows);
            result["more"] = json!(more);
        }
        if op == "artifacts" {
            if state != "completed" {
                ensure!(a["artifactId"].is_null(), "PERMISSION_DENIED");
                return Ok(json!({"items":[]}));
            }
            return native_image::artifacts(&s.db, id, a);
        }
        Ok(result)
    }
}

fn agent_selection(a:&V, enabled:bool, tool:&str, selected:&V, image:bool)->Result<(bool,Option<String>,Option<String>)>{
    let get=|k:&str|->Result<Option<String>>{
        if a.get(k).is_none(){return Ok(None)}
        let name=field(a,k)?;
        ensure!(codex::skills::valid(name),"INVALID_ARGUMENT");
        Ok(Some(name.to_owned()))
    };
    let skill=get("skillName")?;
    let target=get("toolName")?;
    ensure!(skill.is_none() || target.is_none(),"INVALID_ARGUMENT");
    let explicit=skill.is_some() || target.is_some();
    let agent=match a.get("executionMode") {
        None=>explicit,
        Some(m) if m=="agent"=>true,
        Some(m) if m=="text" && !explicit=>false,
        _=>bail!("INVALID_ARGUMENT"),
    };
    if agent {
        ensure!(enabled,"PERMISSION_DENIED");
        ensure!(matches!(tool,"codex"|"claude") && !image && list(&selected["capabilities"]).iter().any(|c|c=="text"),"UNSUPPORTED");
    }
    Ok((agent,skill,target))
}

// Resolve a page concurrently with a deadline below the QUIC RPC budget.
// Each task owns an isolated, provider-local working directory.
pub async fn agent_page(exe:Option<&Path>,adapter:Option<&claude::Adapter>,data:&mut V){
    let Some(rows)=data["items"].as_array_mut() else{return};
    let mut jobs=tokio::task::JoinSet::new();
    for (index,row) in rows.iter().enumerate(){
        if row["agentCapabilities"].is_object() || !row["skills"].is_array() || row["readOnly"]==true || !row["path"].as_str().is_some_and(|p|Path::new(p).is_absolute()){continue}
        let mut page=json!({"items":[row]});
        let exe=exe.map(Path::to_owned);
        let adapter=adapter.cloned();
        jobs.spawn(async move{
            if let Some(e)=exe{codex::skills::decorate(&e,&mut page).await;}
            if let Some(a)=adapter{a.decorate(&mut page).await;}
            (index,page["items"][0].take())
        });
    }
    let _=tokio::time::timeout(Duration::from_secs(18),async{
        while let Some(result)=jobs.join_next().await{
            if let Ok((i,row))=result{rows[i]=row;}
        }
    }).await;
}

fn fit_project_page(data:&mut V,args:&V){
    let Some(rows)=data["items"].as_array_mut() else{return};
    let mut total=0usize;
    let mut keep=0;
    for row in rows.iter_mut(){
        let mut size=row.to_string().len();
        if keep>0 && total+size>112000 {break}
        while size>112000 && row["agentCapabilities"].is_object(){
            let cap=&mut row["agentCapabilities"];
            let key=["tools","skills","plugins","mcpServers"].into_iter().max_by_key(|k|list(&cap[*k]).len()).unwrap();
            let n=list(&cap[key]).len();
            if n==0{break}
            cap[key].as_array_mut().unwrap().truncate(n*3/4);
            cap["partial"]=json!(true);
            row["skills"]=row["agentCapabilities"]["skills"].clone();
            size=row.to_string().len();
        }
        total+=size;keep+=1;
    }
    if keep<rows.len(){
        rows.truncate(keep);
        let offset=args["cursor"].as_str().and_then(|s|s.parse::<usize>().ok()).unwrap_or_default();
        data["nextCursor"]=json!(offset.saturating_add(keep).to_string());
    }
}
