//! Managed Happy only. Local IPC and provider execution, no device transport or model probes.
use super::*;
use std::path::Path;
const TOOLS: [(&str, &str); 3] = [
    ("codex", "Codex"),
    ("claude", "Claude Code"),
    ("antigravity", "Antigravity"),
];

type Pages = std::collections::HashMap<String, V>;
static CACHE: std::sync::Mutex<Option<(String, String, Pages)>> = std::sync::Mutex::new(None);

fn models(tool: &str, id: &str) -> Vec<V> {
    if tool == "claude" && vibe_client::claude_adapter().is_ok() {
        return vibe_client::CLAUDE_LIST
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(owner, _)| owner == id)
            .map(|(_, models)| models.clone())
            .unwrap_or_default();
    }
    if tool != "codex" || local_vibe::trusted(tool).is_err() {
        return vec![];
    }
    let Some(home) = dirs::home_dir() else {
        return vec![];
    };
    let file = local_vibe::location("CODEX_HOME", home.join(".codex")).join("models_cache.json");
    if !file
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() < 16 * 1024 * 1024)
    {
        return vec![];
    }
    let data: V = std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    cached_models(&data)
}
fn cached_models(data: &V) -> Vec<V> {
    data["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["slug"].as_str()?;
            if m["visibility"] != "list"
                || id.is_empty()
                || id.len() > 100
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
            {
                return None;
            }
            Some(
                json!({"id":id,"name":m["display_name"].as_str().unwrap_or(id),"available":true,
            "mode":"agent","capabilities":["text"],"evidence":"localCache","supportedReasoningEfforts":if m["supports_reasoning_effort_updates"]==false {vec![]}else{snv_vibe::effort_levels(&m["supported_reasoning_levels"],"effort")}}),
            )
        })
        .collect()
}
fn decorate(row: &mut V, tool: &str, pages: &Pages, catalog: bool) -> bool {
    let Some(models) = pages
        .get(tool)
        .and_then(V::as_array)
        .filter(|m| !m.is_empty())
    else {
        return false;
    };
    row["readOnly"] = json!(false);
    row["actions"] = json!(["titles", "path", "create", "continue"]);
    row["modelIds"] = json!(models.iter().map(|m| &m["id"]).collect::<Vec<_>>());
    if catalog {
        row["models"] = json!(models);
        row["protocol"] = json!({"localCreate":true,"acceptanceEvidence":true,"dispatch":false,"subscribe":false,"cancel":true});
    }
    true
}
fn prepare(op: &str, a: &mut V, id: &str, rev: &str, pages: Option<&Pages>) -> Result<V> {
    ensure!(
        matches!(op, "create" | "status" | "events" | "cancel" | "reconcile"),
        "PERMISSION_DENIED"
    );
    ensure!(
        a["deviceId"] == id && a["grantId"] == "local" && a["revision"] == rev,
        "AUTH_CHANGED"
    );
    let mut scope = json!({"id":rev,"recipient":id,"deviceId":id,"toolId":"codex","projectWide":true,"projects":[]});
    if op == "create" {
        let pages = pages.context("CATALOG_REQUIRED")?;
        let tool = field(a, "toolId")?.to_owned();
        ensure!(
            matches!(tool.as_str(), "codex" | "claude") && decorate(&mut scope, &tool, pages, true),
            "UNSUPPORTED"
        );
        scope["toolId"] = json!(tool);
        scope["allowNativeSkills"]=json!(true);
        let pid = field(a, "projectId")?.to_owned();
        let p = pages.get(&pid).context("PERMISSION_DENIED")?;
        ensure!(p["toolId"] == tool, "PERMISSION_DENIED");
        let path = field(p, "path")?;
        a["projectId"] = json!(snv_vibe::project_id(rev, &tool, path));
        let mut sessions = vec![];
        if let Some(sid) = a["sessionId"].as_str() {
            if let Some(row) = pages.get(sid) {
                ensure!(row["projectId"] == pid, "PERMISSION_DENIED");
                sessions.push(json!({"id":row["native"]}));
                a["sessionId"] = row["route"].clone();
            }
        } else {
            ensure!(a["sessionId"].is_null(), "INVALID_ARGUMENT");
        }
        scope["projects"] = json!([{"path":path,"sessions":sessions}]);
    }
    if op == "reconcile" && a["taskId"].is_null() {
        a["taskId"] = json!(hash(&format!(
            "{rev}/{}/{}",
            json!(id),
            field(a, "requestId")?
        )));
    }
    a["grantId"] = json!(rev);
    Ok(scope)
}
// Persist only local routing metadata. Never persist titles, messages or login tokens.
fn save_routes(db: &Connection, rev: &str, pages: &Pages) -> Result<()> {
    let routes: Pages = pages
        .iter()
        .filter(|(key, _)| !key.starts_with('['))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS local_routes(slot INTEGER PRIMARY KEY,rev TEXT,body TEXT)",
    )?;
    db.execute(
        "INSERT OR REPLACE INTO local_routes VALUES(1,?,?)",
        rusqlite::params![rev, serde_json::to_string(&routes)?],
    )?;
    Ok(())
}
fn restore_routes(db: &Connection, rev: &str) -> Result<Pages> {
    let body: String = db
        .query_row(
            "SELECT body FROM local_routes WHERE slot=1 AND rev=?",
            [rev],
            |r| r.get(0),
        )
        .context("CATALOG_REQUIRED")?;
    Ok(serde_json::from_str(&body)?)
}
async fn execute(op: &str, args: &V, id: &str, rev: &str) -> Result<V> {
    let mut a = args.clone();
    let scope = {
        let mut cache = CACHE.lock().unwrap();
        if cache.is_none() && op == "create" {
            let mut routes = restore_routes(&db()?, rev)?;
            routes.remove("claude");
            *cache = Some((rev.to_owned(), String::new(), routes));
        }
        let pages = cache
            .as_ref()
            .filter(|(r, _, _)| r == rev)
            .map(|(_, _, p)| p);
        prepare(op, &mut a, id, rev, pages).map_err(|e| anyhow::anyhow!("REJECTED_{e}"))?
    };
    let host = vibe_client::provider()?;
    let mut reply = host.wire(&scope, &json!({"op":op,"args":a})).await;
    if let Some(code) = reply["error"].as_str() {
        let prefix = if reply["acceptance"] == "rejected" {
            "REJECTED_"
        } else {
            ""
        };
        anyhow::bail!("{prefix}{code}")
    }
    let mut result = reply["data"].take();
    if let Some(route) = result["sessionId"].as_str() {
        let cache = CACHE.lock().unwrap();
        if let Some(sid) = cache
            .as_ref()
            .filter(|(r, _, _)| r == rev)
            .and_then(|(_, _, p)| p.get(&format!("route/{route}")))
        {
            result["sessionId"] = sid.clone();
        }
    }
    Ok(result)
}

pub(super) async fn request(tool: &str, args: &V) -> Result<V> {
    let session = local_vibe_session()?;
    let id = field(&auth()?.session, "id")?.to_owned();
    let revision = hash(&format!("local:{id}:{session}"));
    let op = tool
        .strip_prefix("snv_vibe_")
        .context("PERMISSION_DENIED")?
        .to_owned();
    let args = args.clone();
    if !matches!(op.as_str(), "catalog" | "projects" | "sessions") {
        let result = execute(&op, &args, &id, &revision).await?;
        ensure!(local_vibe_session()? == session, "AUTH_CHANGED");
        return Ok(result);
    }
    let projects=op=="projects";
    let (mut result,scan_stamp) = tokio::task::spawn_blocking(move ||->Result<(V,String)> {
        let mut cache=CACHE.lock().unwrap();
        if op=="catalog" && matches!(args["refresh"].as_str(),Some("initial"|"manual")){
            let mut pages=std::collections::HashMap::new();
            for (tool,_) in TOOLS{
                pages.insert(tool.to_owned(),json!(models(tool,&id)));
                let mut top=vibe_history::local_index(&json!({"tool":tool}),100_000)?;
                ensure!(top["more"]!=true,"INCOMPLETE_INDEX");
                for p in top["items"].as_array_mut().context("INCOMPLETE_INDEX")? {
                    let key=field(p,"key")?.to_owned();
                    let value=if p["sessions"].is_array() {
                        json!({"items":p["sessions"].take(),"more":false})
                    } else {vibe_history::local_index(&json!({"tool":tool,"project":key}),100_000)?};
                    ensure!(value["more"]!=true,"INCOMPLETE_INDEX");
                    let pid=hash(&json!([revision,tool,key]).to_string());
                    pages.insert(pid.clone(),json!({"toolId":tool,"path":p["path"]}));
                    for row in value["items"].as_array().context("INCOMPLETE_INDEX")?{
                        let Some(native)=row["id"].as_str() else{continue};
                        let sid=hash(&json!([pid,native]).to_string());
                        let route=hash(&format!("{revision}/{native}"));
                        pages.insert(sid.clone(),json!({"native":native,"route":route,"projectId":pid}));
                        pages.insert(format!("route/{route}"),json!(sid));
                    }
                    pages.insert(json!([tool,key]).to_string(),value);
                }
                pages.insert(json!([tool,null]).to_string(),top);
            }
            save_routes(&db()?,&revision,&pages)?;
            *cache=Some((revision.clone(),nonce(),pages));
        }
        let (login,stamp,pages)=cache.as_ref().context("CATALOG_REQUIRED")?;
        ensure!(*login==revision,"AUTH_CHANGED");
        ensure!(!stamp.is_empty(),"CATALOG_REQUIRED");
        ensure!(args["catalogRevision"].is_null()||args["catalogRevision"]==*stamp,"VERSION_CONFLICT");
        let mut result=query(&op,&args,&id,&revision,|q,n|{
            let page=pages.get(&json!([q["tool"],q["project"]]).to_string()).context("INCOMPLETE_INDEX")?;
            let start=q["offset"].as_u64().unwrap_or(0) as usize;
            let items=page["items"].as_array().context("INCOMPLETE_INDEX")?;
            Ok(json!({"items":items.iter().skip(start).take(n).collect::<Vec<_>>(),"partial":page["partial"]==true,"more":items.len()>start+n}))
        })?;
        if op=="catalog"{
            let d=&mut result["devices"][0];
            d["catalogRevision"]=json!(stamp);
            let mut writable=false;
            for item in d["tools"].as_array_mut().unwrap(){
                let tool=field(item,"id")?.to_owned();
                writable|=decorate(item,&tool,pages,true);
            }
            if writable{d["readOnly"]=json!(false);d["actions"]=json!(["titles","path","create","continue"]);}
        }else{
            let mut writable=false;
            for item in result["items"].as_array_mut().unwrap(){
                let tool=field(item,"toolId")?.to_owned();
                let can_run=decorate(item,&tool,pages,false);
                if op=="projects" && matches!(tool.as_str(),"codex"|"claude") && can_run {item["skills"]=json!([]);}
                writable|=can_run;
            }
            result["readOnly"]=json!(!writable);
        }
        Ok((result,stamp.clone()))
    }).await??;
    if projects {
        let exe=local_vibe::trusted("codex").ok();
        let adapter=vibe_client::claude_adapter().ok();
        let _=tokio::time::timeout(std::time::Duration::from_secs(21),async {
            if let Some(exe)=exe.as_deref(){
                let _=tokio::time::timeout(std::time::Duration::from_secs(16),snv_vibe::codex::skills::local_page(exe,&scan_stamp,&mut result)).await;
            }
            snv_vibe::agent_page(exe.as_deref(),adapter.as_ref(),&mut result).await;
        }).await;
        ensure!(CACHE.lock().unwrap().as_ref().is_some_and(|(_,stamp,_)|stamp==&scan_stamp),"VERSION_CONFLICT");
    }
    ensure!(local_vibe_session()? == session, "AUTH_CHANGED");
    Ok(result)
}

fn query(
    op: &str,
    a: &V,
    id: &str,
    revision: &str,
    read: impl Fn(&V, usize) -> Result<V>,
) -> Result<V> {
    ensure!(
        matches!(op, "catalog" | "projects" | "sessions"),
        "PERMISSION_DENIED"
    );
    if op != "catalog" {
        ensure!(
            a["deviceId"] == id && a["grantId"] == "local" && a["revision"] == revision,
            "AUTH_CHANGED"
        );
    }
    ensure!(a["local"] != false, "INVALID_ARGUMENT");
    let wanted = if op == "catalog" {
        "*"
    } else {
        field(a, "toolId")?
    };
    ensure!(
        TOOLS.iter().any(|(k, _)| *k == wanted) || (wanted == "*" && op != "sessions"),
        "INVALID_ARGUMENT"
    );
    let offset = a["cursor"]
        .as_str()
        .unwrap_or("0")
        .parse::<usize>()
        .context("INVALID_ARGUMENT")?;
    ensure!(offset <= 1_000_000 && offset % 5 == 0, "INVALID_ARGUMENT");
    let q = a["query"].as_str().unwrap_or("").trim().to_lowercase();
    let mut tools = vec![];
    let mut items = vec![];
    let mut partial = false;
    let mut more = false;
    let mut found = false;
    for (tool, name) in TOOLS {
        if wanted != "*" && wanted != tool {
            continue;
        }
        let page = match read(&json!({"tool":tool}), 100_000) {
            Ok(p) => p,
            Err(_) if wanted == "*" => {
                partial = true;
                json!({"items":[],"partial":true})
            }
            Err(_) => bail!("RESOURCE_UNAVAILABLE"),
        };
        let incomplete = page["partial"] == true || page["more"] == true;
        partial |= incomplete;
        let rows = page["items"].as_array().context("RESOURCE_UNAVAILABLE")?;
        if op == "catalog" {
            tools.push(json!({"id":tool,"name":name,"models":[],"actions":["titles","path"],"projectCount":rows.len(),"partial":incomplete,"readOnly":true,"local":true}));
            continue;
        }
        for row in rows {
            let Some(key) = row["key"].as_str() else {
                partial = true;
                continue;
            };
            let pid = hash(&json!([revision, tool, key]).to_string());
            if op == "sessions" {
                if a["projectId"] != pid {
                    continue;
                }
                found = true;
                let start = if q.is_empty() { offset } else { 0 };
                let p = read(
                    &json!({"tool":tool,"project":key,"offset":start}),
                    if q.is_empty() { 5 } else { 100_000 },
                )
                .map_err(|_| anyhow::anyhow!("RESOURCE_UNAVAILABLE"))?;
                partial |= p["partial"] == true;
                more = p["more"] == true && q.is_empty();
                partial |= !q.is_empty() && p["more"] == true;
                for s in p["items"].as_array().context("RESOURCE_UNAVAILABLE")? {
                    items.push(json!({"sessionId":hash(&json!([pid,s["id"]]).to_string()),"toolId":tool,"projectId":pid,"title":s["title"],"updatedAt":s["updatedAt"],"local":true,"readOnly":true}));
                }
                break;
            }
            let path = row["path"].as_str().unwrap_or_default();
            let name = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Project");
            items.push(json!({"projectId":pid,"toolId":tool,"name":name,"path":path,"updatedAt":row["updatedAt"],"shared":false,"local":true,"readOnly":true}));
        }
    }
    if op == "catalog" {
        return Ok(
            json!({"devices":[{"deviceId":id,"name":"本机","grantId":"local","revision":revision,"online":true,"route":"local","local":true,"readOnly":true,"actions":["titles","path"],"tools":tools,"partial":partial}]}),
        );
    }
    ensure!(op != "sessions" || found, "RESOURCE_UNAVAILABLE");
    if !q.is_empty() {
        items.retain(|x| {
            ["path", "name", "title"].iter().any(|k| {
                x[*k]
                    .as_str()
                    .is_some_and(|s| s.to_lowercase().contains(&q))
            })
        });
    }
    if op == "projects" {
        items.sort_by_key(|p| std::cmp::Reverse(p["updatedAt"].as_i64().unwrap_or_default()));
    }
    let skip = if op == "sessions" && q.is_empty() {
        0
    } else {
        offset
    };
    let next = (more || items.len() > skip + 5).then(|| (offset + 5).to_string());
    Ok(
        json!({"items":items.into_iter().skip(skip).take(5).collect::<Vec<_>>(),"nextCursor":next,"partial":partial,"local":true,"readOnly":true}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(a: &V, limit: usize) -> Result<V> {
        if a["tool"] != "codex" {
            return Ok(json!({"items":[]}));
        }
        if a["project"].is_string() {
            let skip = a["offset"].as_u64().unwrap() as usize;
            return Ok(
                json!({"items":(0..7).skip(skip).take(limit).map(|i|json!({"id":format!("private-{i}"),"title":format!("task{i}"),"updatedAt":10-i})).collect::<Vec<_>>(),"more":skip+limit<7}),
            );
        }
        Ok(
            json!({"items":(0..7).map(|i|json!({"key":format!("key{i}"),"path":format!("/{i}/repo"),"updatedAt":i})).collect::<Vec<_>>()}),
        )
    }
    #[test]
    fn local_read_only_pages() -> Result<()> {
        let run = |op: &str, a: &V| query(op, a, "123456789", "rev", fixture);
        let c = run("catalog", &json!({}))?;
        assert_eq!(c["devices"][0]["local"], true);
        assert_eq!(c["devices"][0]["tools"][0]["models"], json!([]));
        let mut a = json!({"deviceId":"123456789","grantId":"local","revision":"rev","toolId":"*"});
        let page = run("projects", &a)?;
        assert_eq!(page["items"][0]["path"], "/6/repo");
        assert_eq!(page["nextCursor"], "5");
        assert_ne!(page["items"][0]["projectId"], page["items"][1]["projectId"]);
        a["cursor"] = json!("5");
        assert_eq!(run("projects", &a)?["items"].as_array().unwrap().len(), 2);
        a["toolId"] = json!("codex");
        a["projectId"] = page["items"][0]["projectId"].clone();
        let p = run("sessions", &a)?;
        assert_eq!(p["items"][0]["title"], "task5");
        assert!(p["nextCursor"].is_null());
        assert!(!p.to_string().contains("private-"));
        a["cursor"] = json!("0");
        assert_eq!(run("sessions", &a)?["nextCursor"], "5");
        a["query"] = json!("TASK6");
        assert_eq!(run("sessions", &a)?["items"][0]["title"], "task6");
        a["projectId"] = json!("bad");
        assert!(run("sessions", &a).is_err());
        for op in ["create", "manage", "history", "artifacts", "status"] {
            assert!(run(op, &a).is_err());
        }
        a["revision"] = json!("old");
        assert!(run("projects", &a).is_err());
        Ok(())
    }
}

#[cfg(test)]
mod execution_tests {
    use super::*;
    fn sample() -> (Pages, V) {
        let mut p = Pages::new();
        p.insert(
            "codex".into(),
            json!(cached_models(&json!({"models":[
                {"slug":"example","visibility":"list"},{"slug":"hidden","visibility":"hide"}
            ]}))),
        );
        p.insert(
            "pid".into(),
            json!({"toolId":"codex","path":std::env::temp_dir()}),
        );
        p.insert(
            "sid".into(),
            json!({"native":"fixture","route":hash("rev/fixture"),"projectId":"pid"}),
        );
        (
            p,
            json!({"deviceId":"123","grantId":"local","revision":"rev","toolId":"codex","projectId":"pid","sessionId":"sid","modelId":"example","requestId":"req","prompt":"fixture"}),
        )
    }
    #[test]
    fn local_routes_only() {
        let (mut p, a) = sample();
        let db = Connection::open_in_memory().unwrap();
        p.insert("[page]".into(), json!({"title":"private"}));
        save_routes(&db, "rev", &p).unwrap();
        assert!(restore_routes(&db, "old").is_err());
        let p = restore_routes(&db, "rev").unwrap();
        assert!(!p.contains_key("[page]"));
        assert_eq!(p["codex"].as_array().unwrap().len(), 1);
        for (k, v) in [
            ("toolId", "antigravity"),
            ("deviceId", "other"),
            ("revision", "old"),
            ("grantId", "remote"),
            ("projectId", "other"),
        ] {
            let mut bad = a.clone();
            bad[k] = json!(v);
            assert!(prepare("create", &mut bad, "123", "rev", Some(&p)).is_err());
        }
        assert!(prepare("manage", &mut a.clone(), "123", "rev", Some(&p)).is_err());
        let mut row = json!({});
        assert!(decorate(&mut row, "codex", &p, true));
        assert_eq!(row["protocol"]["acceptanceEvidence"], true);
        assert!(!decorate(&mut row, "antigravity", &p, true));
    }
    #[tokio::test]
    async fn local_delivery_without_model() -> Result<()> {
        let (p, mut a) = sample();
        let dir = std::env::temp_dir().join(nonce());
        std::fs::create_dir(&dir)?;
        let host = snv_vibe::Host::open(&dir.join("test.sqlite"), dir.join("missing-fixture.exe"))?;
        let mut status = a.clone();
        let scope = prepare("create", &mut a, "123", "rev", Some(&p))?;
        let r = host.handle(&scope, "create", &a).await?;
        assert_eq!(r["acceptance"], "accepted");
        assert_eq!(r["sessionId"], hash("rev/fixture"));
        let scope = prepare("reconcile", &mut status, "123", "rev", None)?;
        assert_eq!(
            host.handle(&scope, "reconcile", &status).await?["taskId"],
            r["taskId"]
        );
        status["afterSeq"] = json!(0);
        assert!(host.handle(&scope, "events", &status).await?["items"].is_array());
        host.shutdown();
        Ok(())
    }
}
