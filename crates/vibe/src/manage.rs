//! Provider-owned overlays. No Codex store is opened for writing.
use super::*;
const WRITES: &[&str] = &[
    "project.register",
    "project.update",
    "project.unshare",
    "session.hide",
    "session.rename",
    "session.archive",
    "session.restore",
];
pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch("BEGIN IMMEDIATE;
 CREATE TABLE IF NOT EXISTS managed_projects(g TEXT,path TEXT,name TEXT,version INTEGER,shared INTEGER,stamp INTEGER,PRIMARY KEY(g,path));
 CREATE TABLE IF NOT EXISTS hidden_sessions(g TEXT,path TEXT,native TEXT,PRIMARY KEY(g,path,native));
 CREATE TABLE IF NOT EXISTS managed_threads(native TEXT PRIMARY KEY, version INTEGER, name TEXT, archived INTEGER);
 CREATE TABLE IF NOT EXISTS restored_threads(native TEXT PRIMARY KEY, stamp INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS management_log(g TEXT,req TEXT,fp TEXT,actor TEXT,op TEXT,target TEXT,stamp INTEGER,result TEXT,PRIMARY KEY(g,req));
 COMMIT;")?;
    Ok(())
}
pub(super) fn forget(db: &Connection, g: &str) -> Result<()> {
    for table in ["managed_projects", "hidden_sessions", "management_log"] {
        db.execute(&format!("DELETE FROM {table} WHERE g=?"), [g])?;
    }
    Ok(())
}
fn name(a: &V) -> Result<&str> {
    let n = field(a, "name")?.trim();
    ensure!(
        (1..=80).contains(&n.chars().count())
            && !matches!(n, "." | "..")
            && !n.chars().any(|c| c.is_control() || matches!(c, '/' | '\\')),
        "INVALID_ARGUMENT"
    );
    Ok(n)
}
fn permits(r: &V, op: &str) -> bool {
    list(&r["management"]).iter().any(|v| v == op)
}
fn titles(r: &V) -> bool {
    list(&r["actions"]).iter().any(|v| v == "titles")
}
fn codex_scope(scope: &V) -> Result<&V> {
    std::iter::once(scope)
        .chain(list(&scope["extra"]))
        .find(|r| r["toolId"] == "codex" && r["mediaVersion"].is_null())
        .context("PERMISSION_DENIED")
}
pub fn canonical_dir(path: &str) -> Result<PathBuf> {
    let p = Path::new(path);
    ensure!(
        p.is_absolute() && p.is_dir() && p.parent().is_some(),
        "PERMISSION_DENIED"
    );
    for part in p.ancestors() {
        let meta = std::fs::symlink_metadata(part).context("PERMISSION_DENIED")?;
        ensure!(!meta.is_symlink(), "PERMISSION_DENIED");
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(meta.file_attributes() & 0x400 == 0, "PERMISSION_DENIED");
        }
    }
    ensure!(
        !p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir)),
        "PERMISSION_DENIED"
    );
    Ok(p.canonicalize().context("PERMISSION_DENIED")?)
}
pub(super) fn check_dir(p: &V) -> Result<()> {
    if let Some(root) = p["canonical"].as_str() {
        ensure!(
            canonical_dir(field(p, "path")?)? == Path::new(root),
            "PERMISSION_DENIED"
        );
    }
    Ok(())
}
pub(super) fn task_visible(db: &Connection, g: &str, id: &str) -> Result<()> {
    let blocked:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks t WHERE t.id=? AND t.g=? AND (
 EXISTS(SELECT 1 FROM managed_projects p WHERE p.g=t.g AND p.path=t.project AND NOT p.shared)
 OR EXISTS(SELECT 1 FROM hidden_sessions h WHERE h.g=t.g AND h.path=t.project AND h.native=t.native)
 OR EXISTS(SELECT 1 FROM managed_threads m WHERE m.native=t.native AND m.archived) OR EXISTS(SELECT 1 FROM restored_threads r WHERE r.native=t.native AND r.stamp>=t.stamp)))",(id,g),|r|r.get(0))?;
    ensure!(!blocked, "PERMISSION_DENIED");
    Ok(())
}
fn key(g: &str, p: &V) -> Result<String> {
    Ok(opaque(g, &format!("folder/{}", field(p, "seed")?)))
}
fn version(a: &V, ver: &V) -> Result<()> {
    ensure!(
        field(a, "expectedVersion")? == field(ver, "version")?,
        "VERSION_CONFLICT"
    );
    Ok(())
}
fn resource<'a>(r: &'a V, g: &str, a: &V) -> Result<&'a V> {
    let id = field(a, "projectId")?;
    list(&r["projects"])
        .iter()
        .find(|p| p["path"].as_str().is_some_and(|path| opaque(g, path) == id))
        .context("PERMISSION_DENIED")
}
impl Host {
    pub(super) fn effective(&self, scope: &V) -> Result<V> {
        let g = field(scope, "id")?;
        let s = self.state.lock().unwrap();
        ensure!(!s.revoked.contains(g), "AUTH_CHANGED");
        let mut effective = scope.clone();
        let apply = |r: &mut V| -> Result<()> {
            if r["toolId"] != "codex" {
                return Ok(());
            }
            let mut projects = vec![];
            for p in list(&r["projects"]).iter().chain(list(&r["folders"])) {
                let path = field(p, "path")?;
                let change=s.db.query_row("SELECT name,version,shared,stamp FROM managed_projects WHERE g=? AND path=?",(g,path),|row|Ok((row.get::<_,String>(0)?,row.get::<_,i64>(1)?,row.get::<_,bool>(2)?,row.get::<_,i64>(3)?))).optional()?;
                let mut item = p.clone();
                if let Some((name, ver, shared, stamp)) = change {
                    if !shared {
                        continue;
                    }
                    item["version"] = json!(ver.to_string());
                    item["updatedAt"] = json!(stamp);
                    item["displayName"] = json!(name);
                } else if p["seed"].is_string() {
                    continue;
                } else {
                    item["version"] = json!("1")
                }
                projects.push(item);
            }
            r["projects"] = json!(projects);
            Ok(())
        };
        apply(&mut effective)?;
        if let Some(extra) = effective["extra"].as_array_mut() {
            for r in extra {
                apply(r)?
            }
        }
        Ok(effective)
    }
    pub(super) fn filter_sessions(
        &self,
        g: &str,
        path: &str,
        rows: &mut Vec<V>,
        archived: bool,
        scope: &V,
    ) -> Result<()> {
        let s = self.state.lock().unwrap();
        let index = if self.exe.is_file()
            && titles(scope)
            && rows
                .iter()
                .any(|r| r["id"].as_str().is_some_and(|s| s.len() == 36))
        {
            codex::index().ok()
        } else {
            None
        };
        let mut q=s.db.prepare("SELECT COALESCE(m.version,1),m.name,COALESCE(m.archived,0),(EXISTS(SELECT 1 FROM hidden_sessions WHERE g=?1 AND path=?2 AND native=?3) OR EXISTS(SELECT 1 FROM restored_threads WHERE native=?3 AND stamp>=?4)) FROM (SELECT 1) LEFT JOIN managed_threads m ON m.native=?3")?;
        let mut visible = vec![];
        for mut row in rows.drain(..) {
            let id = field(&row, "id")?;
            let (ver, title, stored, hidden) = q.query_row(
                (
                    g,
                    path,
                    id,
                    if scope["projectWide"] == true {
                        i64::MAX
                    } else {
                        scope["issuedAt"].as_i64().unwrap_or(0)
                    },
                ),
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, bool>(3)?,
                    ))
                },
            )?;
            if hidden {
                continue;
            }
            let current = index
                .as_ref()
                .and_then(|db| codex::summary(db, path, id).ok());
            let stored = if scope["projectWide"] == true {
                current.as_ref().map(|x| x.0).unwrap_or(stored)
            } else {
                stored
            };
            if stored != archived || current.as_ref().is_some_and(|(a, _)| *a != archived) {
                continue;
            }
            if let Some(title) = current.and_then(|(_, name)| name).or(title) {
                row["title"] = json!(title)
            }
            row["version"] = json!(ver.to_string());
            row["archived"] = json!(stored);
            visible.push(row)
        }
        *rows = visible;
        Ok(())
    }
    fn folders(&self, g: &str, r: &V) -> Result<Vec<V>> {
        let s = self.state.lock().unwrap();
        let mut items = vec![];
        for p in list(&r["folders"]) {
            let path = field(p, "path")?;
            if p["expiresAt"].as_u64().unwrap_or(0) <= now() * 1000
                || check_dir(p).is_err()
                || s.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM managed_projects WHERE g=? AND path=?)",
                    (g, path),
                    |r| r.get::<_, bool>(0),
                )?
            {
                continue;
            }
            items.push(json!({"folderRef":key(g,p)?,"name":Path::new(path).file_name().and_then(|s|s.to_str()),"version":"1","expiresAt":p["expiresAt"]}));
        }
        Ok(items)
    }
    pub(super) async fn manage(&self, scope: &V, a: &V) -> Result<V> {
        let g = field(scope, "id")?;
        ensure!(a["toolId"] == "codex", "UNSUPPORTED");
        let op = field(a, "operation")?;
        let req = field(a, "requestId")?;
        ensure!(
            req.len() <= 128
                && a.as_object().unwrap().keys().all(|k| matches!(
                    k.as_str(),
                    "deviceId"
                        | "grantId"
                        | "revision"
                        | "toolId"
                        | "operation"
                        | "requestId"
                        | "expectedVersion"
                        | "folderRef"
                        | "projectId"
                        | "sessionId"
                        | "name"
                        | "cursor"
                        | "query"
                )),
            "INVALID_ARGUMENT"
        );
        let r = codex_scope(scope)?;
        ensure!(
            !a["sessionId"].is_string() || a["projectId"].is_string(),
            "INVALID_ARGUMENT"
        );
        ensure!(
            !self.state.lock().unwrap().revoked.contains(g),
            "AUTH_CHANGED"
        );
        if !WRITES.contains(&op) {
            return self.operation(scope, a).await;
        }
        ensure!(permits(r, op), "PERMISSION_DENIED");
        ensure!(
            !op.starts_with("project.") || a["sessionId"].is_null(),
            "INVALID_ARGUMENT"
        );
        let fp = hash(&a.to_string());
        let request = if scope["projectWide"] == true {
            hash(&format!("{}/{}", scope["recipient"], req))
        } else {
            hash(req)
        };
        {
            let s = self.state.lock().unwrap();
            let previous =
                s.db.query_row(
                    "SELECT fp,result FROM management_log WHERE g=? AND req=?",
                    (g, &request),
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
                )
                .optional()?;
            if let Some((prior, reply)) = previous {
                ensure!(prior == fp, "IDEMPOTENCY_CONFLICT");
                let reply: V = serde_json::from_str(&reply.context("OUTCOME_UNKNOWN")?)?;
                if let Some(code) = reply["error"].as_str() {
                    bail!("{}", code)
                }
                return Ok(reply);
            }
            let target = hash(&json!([a["projectId"], a["sessionId"], a["folderRef"]]).to_string());
            s.db.execute(
                "INSERT INTO management_log VALUES(?,?,?,?,?,?,unixepoch(),NULL)",
                params![
                    g,
                    request,
                    fp,
                    scope["recipient"].as_str().unwrap_or_default(),
                    op,
                    target
                ],
            )?;
        }
        let outcome = self.operation(scope, a).await;
        let s = self.state.lock().unwrap();
        ensure!(!s.revoked.contains(g), "AUTH_CHANGED");
        let value = match &outcome {
            Ok(v) => v.clone(),
            Err(e) => json!({"error":safe_code(e)}),
        };
        s.db.execute(
            "UPDATE management_log SET result=? WHERE g=? AND req=?",
            (value.to_string(), g, &request),
        )?;
        outcome
    }
    async fn operation(&self, scope: &V, a: &V) -> Result<V> {
        let g = field(scope, "id")?;
        let effective = self.effective(scope)?;
        let r = codex_scope(&effective)?;
        let op = field(a, "operation")?;
        let caps = |ops: Vec<&str>, v: &V| json!({"operations":ops,"version":v,"confirmation":[],"desktop":"manual_required"});
        if op == "session.delete" {
            bail!("UNSUPPORTED")
        }
        if op == "capabilities" && a["projectId"].is_null() {
            ensure!(a["sessionId"].is_null(), "INVALID_ARGUMENT");
            let ops = if permits(r, "project.register") && !self.folders(g, r)?.is_empty() {
                vec!["project.folders", "project.register"]
            } else {
                vec![]
            };
            return Ok(caps(ops, &json!("1")));
        }
        if op == "project.folders" {
            ensure!(permits(r, "project.register"), "PERMISSION_DENIED");
            return page(self.folders(g, r)?, a, false);
        }
        if op == "project.register" {
            let reference = field(a, "folderRef")?;
            let p = list(&r["folders"])
                .iter()
                .find(|p| key(g, p).ok().as_deref() == Some(reference))
                .context("PERMISSION_DENIED")?;
            ensure!(
                p["expiresAt"].as_u64().unwrap_or(0) > now() * 1000,
                "FOLDER_EXPIRED"
            );
            ensure!(field(a, "expectedVersion")? == "1", "VERSION_CONFLICT");
            ensure!(
                p["canonical"].is_string() && list(&p["sessions"]).is_empty(),
                "PERMISSION_DENIED"
            );
            check_dir(p)?;
            let path = field(p, "path")?;
            ensure!(
                !list(&r["projects"])
                    .iter()
                    .any(|x| x["path"] == path || x["canonical"] == p["canonical"]),
                "ALREADY_EXISTS"
            );
            let s = self.state.lock().unwrap();
            ensure!(!s.revoked.contains(g), "AUTH_CHANGED");
            ensure!(
                s.db.execute(
                    "INSERT OR IGNORE INTO managed_projects VALUES(?,?,?,2,1,?)",
                    params![g, path, name(a)?, now() as i64 * 1000]
                )? == 1,
                "ALREADY_EXISTS"
            );
            return Ok(json!({"projectId":opaque(g,path),"version":"2","shared":true}));
        }
        let p = resource(r, g, a)?;
        let path = field(p, "path")?;
        if op == "capabilities" && a["sessionId"].is_null() {
            let mut ops = vec![];
            for k in ["project.update", "project.unshare"] {
                if permits(r, k) {
                    ops.push(k)
                }
            }
            if titles(r) && permits(r, "session.restore") {
                ops.push("session.archived")
            }
            return Ok(caps(ops, &p["version"]));
        }
        if matches!(op, "project.update" | "project.unshare") {
            version(a, p)?;
            let share = op == "project.update";
            let label = if share { name(a)? } else { "" };
            let s = self.state.lock().unwrap();
            ensure!(!s.revoked.contains(g), "AUTH_CHANGED");
            if !share {
                ensure!(!s.db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE g=? AND project=? AND state IN ('queued','running','unknown'))",(g,path),|r|r.get::<_,bool>(0))?,"SESSION_BUSY");
            }
            let ver:i64=s.db.query_row("INSERT INTO managed_projects VALUES(?,?,?,2,?,?) ON CONFLICT(g,path) DO UPDATE SET name=excluded.name,version=version+1,shared=excluded.shared,stamp=excluded.stamp RETURNING version",params![g,path,label,share,now() as i64*1000],|r|r.get(0))?;
            return Ok(
                json!({"projectId":a["projectId"],"shared":share,"version":ver.to_string()}),
            );
        }
        ensure!(titles(r), "PERMISSION_DENIED");
        let mut rows = self.routes_for(g,p,path,a,None,op=="session.archived" || scope["catalogRevision"].is_null())?;
        let archived = op == "session.archived" || op == "session.restore";
        self.filter_sessions(g, path, &mut rows, archived, r)?;
        if op == "session.archived" {
            ensure!(permits(r, "session.restore"), "PERMISSION_DENIED");
            let items=rows.iter().map(|v|json!({"sessionId":v["sessionId"],"version":v["version"],"title":v["title"],"updatedAt":v["updatedAt"],"archived":true})).collect();
            return page(items, a, true);
        }
        let sid = field(a, "sessionId")?;
        if op == "capabilities"
            && permits(r, "session.restore")
            && !rows.iter().any(|v| v["sessionId"] == sid)
        {
            rows = self.sessions(g, p, &r["actions"], path)?;
            self.filter_sessions(g, path, &mut rows, true, r)?;
        }
        let item = rows
            .iter()
            .find(|v| v["sessionId"] == sid)
            .context("PERMISSION_DENIED")?;
        let native = field(item, "id")?;
        let archived = item["archived"] == true;
        if op == "desktop.attachSession" && !archived {
            return Ok(
                json!({"status":"manual_required","instructions":"在提供端 Codex 的 Projects 中核对来源目录。选中目标会话，在标题菜单中选择 Move to project，再核对项目和会话。"}),
            );
        }
        if op == "capabilities" {
            let mut ops = vec![];
            if !archived {
                ops.push("desktop.attachSession");
                if permits(r, "session.hide") {
                    ops.push("session.hide")
                }
            }
            if ["session.rename", "session.archive", "session.restore"]
                .iter()
                .any(|x| permits(r, x))
                && check_dir(p).is_ok()
            {
                let methods = self
                    .protocol
                    .get_or_init(|| codex::management_methods(&self.exe))
                    .await;
                for (k, m) in [
                    ("session.rename", "thread/name/set"),
                    ("session.archive", "thread/archive"),
                    ("session.restore", "thread/unarchive"),
                ] {
                    if permits(r, k)
                        && archived == (k == "session.restore")
                        && methods.contains(m)
                        && codex::native_check(path, native, k).is_ok()
                    {
                        ops.push(k)
                    }
                }
            }
            return Ok(caps(ops, &item["version"]));
        }
        ensure!(
            matches!(
                op,
                "session.rename" | "session.hide" | "session.archive" | "session.restore"
            ),
            "UNSUPPORTED"
        );
        version(a, item)?;
        {
            let s = self.state.lock().unwrap();
            ensure!(!s.revoked.contains(g), "AUTH_CHANGED");
            ensure!(!s.db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE native=? AND state IN ('queued','running','unknown'))",[native],|r|r.get::<_,bool>(0))?,"SESSION_BUSY");
            if op == "session.hide" {
                s.db.execute(
                    "INSERT INTO hidden_sessions VALUES(?,?,?)",
                    (g, path, native),
                )?;
                return Ok(json!({"sessionId":sid,"version":next(item)?,"hidden":true}));
            }
        }
        check_dir(p)?;
        let method = match op {
            "session.rename" => "thread/name/set",
            "session.archive" => "thread/archive",
            "session.restore" => "thread/unarchive",
            _ => bail!("UNSUPPORTED"),
        };
        let methods = self
            .protocol
            .get_or_init(|| codex::management_methods(&self.exe))
            .await;
        ensure!(methods.contains(method), "UNSUPPORTED");
        let label = if op == "session.rename" {
            Some(name(a)?)
        } else {
            None
        };
        let version = next(item)?;
        tokio::time::timeout(
            Duration::from_secs(12),
            codex::mutate(self, g, path, native, op, method, label),
        )
        .await
        .context("OUTCOME_UNKNOWN")??;
        let mut s = self.state.lock().unwrap();
        ensure!(!s.revoked.contains(g), "AUTH_CHANGED");
        let tx = s.db.transaction()?;
        tx.execute("INSERT INTO managed_threads(native,version,name,archived) VALUES(?1,?2,?3,?4) ON CONFLICT(native) DO UPDATE SET version=?2,name=COALESCE(?3,name),archived=?4",params![native,version,label,op=="session.archive"])?;
        if op == "session.restore" && r["projectWide"] != true {
            tx.execute(
                "INSERT OR REPLACE INTO restored_threads VALUES(?,?)",
                (native, now() as i64 * 1000),
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO hidden_sessions VALUES(?,?,?)",
                (g, path, native),
            )?;
        }
        tx.commit()?;
        Ok(
            json!({"sessionId":sid,"version":version,"archived":op=="session.archive","hidden":op=="session.restore"}),
        )
    }
}
fn next(item: &V) -> Result<String> {
    Ok((field(item, "version")?.parse::<u64>()? + 1).to_string())
}
pub(super) fn operations(r:&V,methods:&HashSet<String>)->Vec<&'static str>{
 if r["toolId"]!="codex"{return vec![];}
 let mut out=vec![];
 for op in ["project.register","project.update","project.unshare","session.hide"]{
  if permits(r,op){out.push(op);}
 }
 if titles(r){
  out.push("desktop.attachSession");
  for (op,method) in [("session.rename","thread/name/set"),("session.archive","thread/archive"),("session.restore","thread/unarchive")]{
   if permits(r,op)&&methods.contains(method){out.push(op);}
  }
  if permits(r,"session.restore"){out.push("session.archived");}
 }
 if permits(r,"project.register"){out.push("project.folders");}
 out
}
pub(super) fn safe_code(error: &anyhow::Error) -> String {
    let code = error.to_string();
    match code.as_str() {
        "AUTH_CHANGED" | "OWNER_AUTO_REQUIRED" | "CATALOG_REQUIRED"
        | "INVALID_ARGUMENT"
        | "SESSION_BUSY"
        | "SESSION_CONFLICT"
        | "SELF_DISPATCH"
        | "DECISION_STALE" | "UPGRADE_REQUIRED" | "NOT_FOUND"
        | "PERMISSION_DENIED"
        | "IDEMPOTENCY_CONFLICT"
        | "OUTCOME_UNKNOWN"
        | "UNSUPPORTED"
        | "VERSION_CONFLICT"
        | "FOLDER_EXPIRED"
        | "ALREADY_EXISTS" => code,
        _ => "REQUEST_FAILED".into(),
    }
}
