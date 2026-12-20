//! Provider-side Vibe authorization. Scope is supplied by the authenticated ticket owner only.
pub mod acp;
pub mod claude;
pub mod codex;
mod manage;
mod native_image;
pub use manage::canonical_dir;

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
    db: Connection,
    notice: Option<V>,
    jobs: HashMap<String, AbortHandle>,
    revoked: HashSet<String>,
    reviews: HashMap<String, (String, V, tokio::sync::oneshot::Sender<bool>)>,
}
pub struct Host {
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
            CREATE TABLE IF NOT EXISTS task_actor(task TEXT PRIMARY KEY,actor TEXT);
            CREATE INDEX IF NOT EXISTS by_scope ON tasks(g,project,native);
            CREATE TABLE IF NOT EXISTS native_images(task TEXT PRIMARY KEY,aid TEXT,content BLOB);
            CREATE TABLE IF NOT EXISTS events(task TEXT,seq INTEGER,body TEXT,PRIMARY KEY(task,seq));
            INSERT INTO events SELECT id,1+coalesce((SELECT max(seq) FROM events WHERE task=id),0),'{\"type\":\"state\",\"state\":\"unknown\"}' FROM tasks WHERE state in ('queued','running');
            UPDATE tasks SET state='unknown' WHERE state in ('queued','running');
            COMMIT;")?;
        manage::init(&db)?;
        Ok(Arc::new(Self {
            gate: Default::default(),
            protocol: Default::default(),
            state: Mutex::new(State {
                db,
                notice: None,
                jobs: HashMap::new(),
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
        let approved = matches!(
            tokio::time::timeout(Duration::from_secs(90), rx).await,
            Ok(Ok(true))
        );
        let mut s = self.state.lock().unwrap();
        s.reviews.remove(id);
        ensure!(s.jobs.contains_key(id), "AUTH_CHANGED");
        Self::record(
            &s.db,
            id,
            json!({"type":"progress","stage":if approved{"approved"}else{"denied"}}),
        )?;
        ensure!(approved, "PERMISSION_DENIED");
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
        let mut s = self.state.lock().unwrap();
        s.reviews.clear();
        let jobs = std::mem::take(&mut s.jobs);
        for (id, job) in jobs {
            job.abort();
            let _ = Self::transition(&mut s, &id, "unknown", None);
        }
    }
    pub fn disconnect(&self, g: &str, peer: &str) -> Result<()> {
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
        let mut s = self.state.lock().unwrap();
        s.revoked.insert(g.into());
        manage::forget(&s.db, g)?;
        let ids =
            s.db.prepare("SELECT id FROM tasks WHERE g=?")?
                .query_map([g], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            s.reviews.remove(&id);
            if let Some(job) = s.jobs.remove(&id) {
                job.abort();
            }
            s.db.execute("DELETE FROM native_images WHERE task=?", [&id])?;
            s.db.execute("DELETE FROM task_actor WHERE task=?", [&id])?;
            s.db.execute("DELETE FROM events WHERE task=?", [&id])?;
        }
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
        let tx = s.db.transaction()?;
        ensure!(tx.execute(&format!("UPDATE tasks SET state=?,native=coalesce(?,native),stamp=? WHERE id=? AND {LIVE}"),params![state,native,now() as i64*1000,id])?==1,"AUTH_CHANGED");
        Self::record(&tx, id, json!({"type":"state","state":state}))?;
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
    fn sessions(&self, g: &str, p: &V, actions: &V, project: &str) -> Result<Vec<V>> {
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
            v["actions"] = actions.clone();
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
            Ok(data) => json!({"data":data}),
            Err(e) => json!({"error":manage::safe_code(&e)}),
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
        if op == "catalog" {
            let tools = resources.clone().map(|r| {
                let tool=r["toolId"].as_str().unwrap_or_default();
                let models=list(&r["models"]).iter().filter(|m|supported_model(tool,m)).map(|m|{
                    let mut v=m.clone();
                    v["source"]=json!("builtin");
                    v
                }).collect::<Vec<_>>();
                json!({"id":tool,"name":r["name"],"models":models,"actions":r["actions"],"projectCount":list(&r["projects"]).len()})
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
                json!({"deviceId":scope["deviceId"],"grantId":g,"revision":g,"online":true,"tools":tools,"actions":union}),
            );
        }
        ensure!(
            a["deviceId"] == scope["deviceId"] && a["grantId"] == g && a["revision"] == g,
            "AUTH_CHANGED"
        );
        if matches!(op, "status" | "events" | "cancel" | "artifacts") {
            return self.task(g, op, a);
        }
        if op == "projects" {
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
                    items.push(json!({
                        "toolId":tool, "projectId":opaque(g,&key),
                        "name":p["displayName"].as_str().or_else(||Path::new(path).file_name().and_then(|s|s.to_str())).unwrap_or("Project"),
                        "version":p["version"].as_str().unwrap_or("1"),"shared":true,
                        "directoryAvailable":Path::new(path).is_dir(),"desktop":"manual_required",
                        "path":paths.then_some(path),
                        "updatedAt":p["updatedAt"].as_i64().max(recent.get(&key).copied())
                    }));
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
        let projects = list(&scope["projects"]);
        let p = projects
            .iter()
            .find(|p| a["projectId"] == opaque(g, &bucket(p["path"].as_str().unwrap_or_default())))
            .context("PERMISSION_DENIED")?;
        let project = bucket(field(p, "path")?);
        let mut rows = self.sessions(g, p, actions, &project)?;
        if tool == "codex" {
            self.filter_sessions(g, &project, &mut rows, false, scope)?;
            if op == "create" || op == "history" {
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
        let native = if a["sessionId"].is_null() {
            None
        } else {
            let v = rows
                .iter()
                .find(|v| v["sessionId"] == a["sessionId"])
                .context("PERMISSION_DENIED")?;
            Some(field(v, "id")?.to_owned())
        };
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
        ensure!(op == "create", "UNSUPPORTED");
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
        let image = native_image::allowed(tool, selected);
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
        let id = if scope["projectWide"] == true {
            opaque(g, &format!("{recipient}/{request}"))
        } else {
            opaque(g, request)
        };
        let cwd = PathBuf::from(field(p, "path")?);
        ensure!(cwd.is_absolute() && cwd.is_dir(), "UNSUPPORTED");
        let kind = if image { "codex-image" } else { tool }.to_owned();
        let fp = hash(&json!([model, prompt, native, project]).to_string());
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
                ensure!(s.jobs.len() < 10, "SESSION_BUSY");
                ensure!(!s.db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM tasks WHERE native=? AND ({LIVE} OR state='unknown'))"),[native.as_deref()],|r|r.get::<_,bool>(0))?,"SESSION_BUSY");
                let tx = s.db.transaction()?;
                tx.execute(
                    "INSERT INTO tasks VALUES(?,?,?,?,?,?,'queued')",
                    params![id, g, project, native, now() as i64 * 1000, fp],
                )?;
                tx.execute(
                    "INSERT INTO task_actor VALUES(?,?)",
                    params![id, recipient.as_str().unwrap_or_default()],
                )?;
                Self::record(&tx, &id, json!({"type":"state","state":"queued"}))?;
                tx.commit()?;
                let review = image || use_claude || allowed("approval");
                let persist = allowed("continue") && use_claude;
                let h = self.clone();
                let key = id.clone();
                let job = tokio::spawn(async move {
                    let result = tokio::time::timeout(Duration::from_secs(300), async {
                        if review {
                            h.review(&key,json!({"recipient":recipient,"model":model,"cwd":cwd,"prompt":prompt,"resuming":native.is_some(),"kind":kind})).await?;
                        }
                        if image {
                            codex::generate(&h,&key,&h.exe,&base,&prompt).await
                        } else if use_claude {
                            h.claude
                                .as_ref()
                                .context("UNSUPPORTED")?
                                .run(&h, &key, &cwd, &model, &prompt,native,persist)
                                .await
                        } else {
                            codex::run(&h, &key, &h.exe, &cwd, &model, &prompt, native).await
                        }
                    })
                    .await;
                    let state = match result {
                        Ok(Ok(())) => "completed",
                        Ok(Err(_)) => "failed",
                        Err(_) => "unknown",
                    };
                    let mut s = h.state.lock().unwrap();
                    s.reviews.remove(&key);
                    if s.jobs.remove(&key).is_some() {
                        let _ = Host::transition(&mut s, &key, state, None);
                    }
                });
                s.jobs.insert(id.clone(), job.abort_handle());
            }
        }
        self.task(g, "status", &json!({"taskId":id}))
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
            state = "cancelled".into();
            Self::transition(&mut s, id, &state, None)?;
        }
        let mut result = json!({"taskId":id,"state":state,"sessionId":tid.map(|s|opaque(g,&s))});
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
