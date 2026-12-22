use super::*;
fn scope(id: &str) -> V {
    json!({"id":id,"deviceId":"111111111","toolId":"codex","name":"Codex","actions":["titles","create","continue"],"models":[{"id":"test","available":true}],"projects":[{"path":std::env::temp_dir(),"sessions":[]}]})
}
fn base(id: &str) -> V {
    json!({"deviceId":"111111111","grantId":id,"revision":id,"toolId":"codex","projectId":opaque(id,std::env::temp_dir().to_str().unwrap())})
}

#[tokio::test]
async fn pagination_is_private_and_sorted() -> Result<()> {
    let host = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let mut g = scope("a");
    g["projects"]=json!((1..=8).map(|i|json!({"path":format!("/private/{i}/same"),"updatedAt":i,"sessions":(0..7).map(|n|json!({"id":format!("native-{i}-{n}"),"updatedAt":n,"title":format!("Topic {n}")})).collect::<Vec<_>>()})).collect::<Vec<_>>());
    let mut a = base("a");
    let p = host.handle(&g, "projects", &a).await?;
    assert_eq!(list(&p["items"]).len(), 5);
    assert_eq!(p["items"][0]["updatedAt"], 8);
    assert_ne!(p["items"][0]["projectId"], p["items"][1]["projectId"]);
    assert!(!p.to_string().contains("private"));
    a["cursor"] = p["nextCursor"].clone();
    let more = host.handle(&g, "projects", &a).await?;
    assert_eq!(more["items"][0]["updatedAt"], 3);
    assert!(more["nextCursor"].is_null());
    a["cursor"] = V::Null;
    a["projectId"] = p["items"][0]["projectId"].clone();
    let s = host.handle(&g, "sessions", &a).await?;
    assert_eq!(s["items"][0]["updatedAt"], 6);
    assert!(!s.to_string().contains("native"));
    a["cursor"] = s["nextCursor"].clone();
    assert_eq!(
        list(&host.handle(&g, "sessions", &a).await?["items"]).len(),
        2
    );
    a["cursor"] = V::Null;
    a["query"] = json!("Topic 0");
    assert_eq!(
        host.handle(&g, "sessions", &a).await?["items"][0]["title"],
        "Topic 0"
    );
    a["sessionId"] = s["items"][0]["sessionId"].clone();
    assert!(host.handle(&g, "history", &a).await.is_err());
    Ok(())
}
#[tokio::test]
async fn device_project_page_respects_each_tool() -> Result<()> {
    let host = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let mut g = scope("a");
    g["projects"] = json!(
        (1..=5)
            .map(|i| json!({"path":format!("/private/{i}/same"),"updatedAt":i*2}))
            .collect::<Vec<_>>()
    );
    g["extra"] = json!([{"toolId":"antigravity","actions":["path"],"projects":[{"path":"/private/5/same","updatedAt":9},{"path":"/other/work","updatedAt":7}]}]);
    let mut a = base("a");
    a["toolId"] = json!("*");
    let p = host.handle(&g, "projects", &a).await?;
    let rows = list(&p["items"]);
    assert_eq!(rows.len(), 5);
    assert_eq!(
        rows.iter()
            .map(|r| r["updatedAt"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [10, 9, 8, 7, 6]
    );
    assert!(rows[0]["path"].is_null());
    assert_eq!(rows[1]["path"], "/private/5/same");
    assert_ne!(rows[0]["projectId"], rows[1]["projectId"]);
    a["cursor"] = p["nextCursor"].clone();
    assert_eq!(
        list(&host.handle(&g, "projects", &a).await?["items"]).len(),
        2
    );
    a["cursor"] = V::Null;
    a["query"] = json!("private");
    assert_eq!(
        list(&host.handle(&g, "projects", &a).await?["items"]).len(),
        1
    );
    a["projectId"] = rows[1]["projectId"].clone();
    assert!(host.handle(&g, "sessions", &a).await.is_err());
    a["toolId"] = json!("codex");
    assert!(host.handle(&g, "sessions", &a).await.is_err());
    Ok(())
}
#[tokio::test]
async fn skills_require_host_authority_and_participate_in_dedup() -> Result<()> {
    let host = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let mut grant=scope("skills");
    grant["actions"]=json!(["path","titles","create","continue"]);
    grant["models"][0]["capabilities"]=json!(["text"]);
    let mut a=base("skills");
    a["allowNativeSkills"]=json!(true);
    a["skillName"]=json!("demo");
    a["prompt"]=json!("test");
    a["modelId"]=json!("test");
    a["requestId"]=json!("one");
    assert!(host.handle(&grant,"projects",&a).await?["items"][0]["skills"].is_null());
    assert_eq!(host.handle(&grant,"create",&a).await.unwrap_err().to_string(),"PERMISSION_DENIED");
    grant["allowNativeSkills"]=json!(true);
    assert_eq!(host.handle(&grant,"projects",&a).await?["items"][0]["skills"],json!([]));
    a["skillName"]=json!("../outside");
    assert_eq!(host.handle(&grant,"create",&a).await.unwrap_err().to_string(),"INVALID_ARGUMENT");
    a["skillName"]=json!("demo");
    let t=host.handle(&grant,"create",&a).await?;
    assert_eq!(host.handle(&grant,"create",&a).await?["taskId"],t["taskId"]);
    a["skillName"]=json!("other");
    assert_eq!(host.handle(&grant,"create",&a).await.unwrap_err().to_string(),"IDEMPOTENCY_CONFLICT");
    Ok(())
}
#[tokio::test]
async fn owner_only_serial_dedup_and_replay() -> Result<()> {
    let h = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let g = scope("b");
    let mut a = base("b");
    a["modelId"] = json!("test");
    a["prompt"] = json!("test");
    a["requestId"] = json!("1");
    let task = h.handle(&g, "create", &a).await?;
    assert_eq!(task, h.handle(&g, "create", &a).await?);
    a["prompt"] = json!("different");
    assert_eq!(
        h.handle(&g, "create", &a).await.unwrap_err().to_string(),
        "IDEMPOTENCY_CONFLICT"
    );
    let id = field(&task, "taskId")?;
    h.started(id, "session")?;
    h.emit(id, json!({"type":"text","text":"ok"}))?;
    let s = h.handle(&g, "sessions", &a).await?;
    assert_eq!(list(&s["items"]).len(), 1);
    let mut other = base("c");
    let c = scope("c");
    other["taskId"] = json!(id);
    assert!(h.handle(&c, "status", &other).await.is_err());
    assert_eq!(h.handle(&c, "sessions", &other).await?["items"], json!([]));
    a["sessionId"] = s["items"][0]["sessionId"].clone();
    a["requestId"] = json!("2");
    assert_eq!(
        h.handle(&g, "create", &a).await.unwrap_err().to_string(),
        "SESSION_BUSY"
    );
    a["taskId"] = json!(id);
    a["afterSeq"] = json!(2);
    let batch = h.handle(&g, "events", &a).await?;
    assert_eq!(batch["items"][0]["seq"], 3);
    assert_eq!(batch, h.handle(&g, "events", &a).await?);
    assert_eq!(h.handle(&g, "cancel", &a).await?["state"], "cancelled");
    a["afterSeq"] = json!(4);
    assert_eq!(h.handle(&g, "events", &a).await?["items"], json!([]));
    h.revoke("b")?;
    assert!(h.handle(&g, "events", &a).await.is_err());
    assert!(h.handle(&g, "catalog", &V::Null).await.is_err());
    Ok(())
}
#[test]
fn restart_does_not_reissue() -> Result<()> {
    let file = std::env::temp_dir().join(network::nonce());
    let h = Host::open(&file, PathBuf::new())?;
    h.state.lock().unwrap().db.execute(
        "INSERT INTO tasks VALUES('task','g','p','s',1,'fp','running')",
        [],
    )?;
    drop(h);
    let h = Host::open(&file, PathBuf::new())?;
    let events = h.task("g", "events", &json!({"taskId":"task","afterSeq":0}))?;
    assert_eq!(events["items"][0]["state"], "unknown");
    drop(h);
    std::fs::remove_file(file)?;
    Ok(())
}

#[tokio::test]
async fn temporary_model_is_not_a_tool_wide_grant() -> Result<()> {
    let host = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let pid = project_id("g", "claude", "/demo");
    let other = project_id("g", "claude", "/existing");
    let model = json!({"id":"haiku","available":true,"temporary":true,"expiresAt":(now()+60)*1000,"projectIds":[pid]});
    let g = json!({"id":"g","deviceId":"a","toolId":"claude","actions":["titles","path","create","continue","approval"],"models":[model],"projects":[{"path":"/demo","temporary":true},{"path":"/existing","sessions":[]} ]});
    let a = json!({"deviceId":"a","grantId":"g","revision":"g","toolId":"claude"});
    let c = host.handle(&g, "catalog", &json!({})).await?;
    assert_eq!(c["tools"][0]["models"][0]["projectIds"], json!([pid]));
    let p = host.handle(&g, "projects", &a).await?;
    assert_eq!(list(&p["items"]).len(), 2);
    assert_eq!(p["items"][0]["modelIds"], json!(["haiku"]));
    assert_eq!(p["items"][1]["modelIds"], json!([]));
    assert_eq!(p["items"][1]["actions"], json!(["titles", "path"]));
    assert_eq!(p["items"][1]["readOnly"], true);
    assert!(!model_in_project(&model, &other));
    let mut expired = model.clone();
    expired["expiresAt"] = json!(0);
    assert!(!model_in_project(&expired, &pid));
    assert!(!model_in_project(&json!({"temporary":true}), &pid));
    assert!(model_in_project(&json!({"id":"ordinary"}), &other));
    Ok(())
}

#[tokio::test]
async fn claude_passcode_projects_stay_with_selected_grant() -> Result<()> {
    let host = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let grant = json!({"id":"pass","deviceId":"a","toolId":"claude","actions":["titles","path","create","continue","approval"],"models":[{"id":"explicit","available":true}],"projects":[{"path":"/checked","sessions":[{"id":"old","title":"first"},{"id":"new","title":"second"}]}],"projectWide":true});
    let mut a = json!({"deviceId":"a","grantId":"pass","revision":"pass","toolId":"claude"});
    let p = host.handle(&grant, "projects", &a).await?;
    assert_eq!(list(&p["items"]).len(), 1);
    assert_eq!(p["items"][0]["path"], "/checked");
    assert_eq!(p["items"][0]["modelIds"], json!(["explicit"]));
    a["projectId"] = p["items"][0]["projectId"].clone();
    assert_eq!(
        list(&host.handle(&grant, "sessions", &a).await?["items"]).len(),
        2
    );
    for bad in [
        project_id("pass", "claude", "/unchecked"),
        project_id("owner", "claude", "/checked"),
    ] {
        a["projectId"] = json!(bad);
        assert_eq!(
            host.handle(&grant, "sessions", &a)
                .await
                .unwrap_err()
                .to_string(),
            "PERMISSION_DENIED"
        );
    }
    Ok(())
}

#[tokio::test]
async fn denied_before_provider_has_safe_error() -> Result<()> {
    let h = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let mut g = scope("b");
    g["actions"].as_array_mut().unwrap().push(json!("approval"));
    let mut a = base("b");
    a["modelId"] = json!("test");
    a["prompt"] = json!("test");
    a["requestId"] = json!("review-test");
    a["taskId"] = h.handle(&g, "create", &a).await?["taskId"].clone();
    tokio::task::yield_now().await;
    let token = field(&h.pending()[0], "token")?.to_owned();
    h.decide(&token, false)?;
    tokio::task::yield_now().await;
    let res = h.handle(&g, "status", &a).await?;
    assert_eq!(res["errorCode"], "APPROVAL_DENIED");
    assert!(h.decide(&token, true).is_err());
    assert_eq!(
        public_failure(&anyhow::anyhow!("sensitive internal text")),
        "PROVIDER_FAILED"
    );
    Ok(())
}

fn delivery() -> V {
    let mut a = base("b");
    for(k,v) in json!({"workspaceId":"editing","memberId":"dev","chiefMemberId":"chief","requestId":"open-1","mode":"independent","modelId":"test","intent":"message","dispatchId":"d1","prompt":"hello","sessionRevision":1}).as_object().unwrap(){a[k]=v.clone();}
    a
}
#[tokio::test]
async fn v2_receipts_replay_and_revocation() -> Result<()> {
    let h = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let mut g = scope("b");
    g["recipient"] = json!("peer");
    g["actions"].as_array_mut().unwrap().push(json!("approval"));
    let mut a = delivery();
    assert_eq!(h.handle(&g, "capabilities", &a).await?["version"], 2);
    let binding = h.handle(&g, "session_open", &a).await?;
    assert_eq!(binding, h.handle(&g, "session_open", &a).await?);
    a["sessionRef"] = binding["sessionRef"].clone();
    a["requestId"] = json!("send-1");
    let first = h.handle(&g, "dispatch", &a).await?;
    assert_eq!(first["acceptance"],"accepted");
    assert_eq!(first["requestId"],"send-1");
    assert!(first["acceptedAt"].is_number());
    for _ in 0..100 {
        assert_eq!(
            h.handle(&g, "dispatch", &a).await?["taskId"],
            first["taskId"]
        );
    }
    assert_eq!(
        h.handle(&g, "reconcile", &a).await?["taskId"],
        first["taskId"]
    );
    tokio::task::yield_now().await;
    assert_eq!(h.pending().len(), 1);
    let snapshot = h.handle(&g, "snapshot", &a).await?;
    assert_eq!(snapshot["items"][0]["state"], "accepted");
    assert_eq!(
        snapshot["baseSeq"],
        snapshot["items"].as_array().unwrap().len()
    );
    a["prompt"] = json!("changed");
    assert_eq!(
        h.handle(&g, "dispatch", &a).await.unwrap_err().to_string(),
        "IDEMPOTENCY_CONFLICT"
    );
    a["requestId"] = json!("different");
    assert_eq!(
        h.handle(&g, "dispatch", &a).await.unwrap_err().to_string(),
        "IDEMPOTENCY_CONFLICT"
    );
    a["workspaceId"] = json!("other");
    assert!(h.handle(&g, "dispatch", &a).await.is_err());
    h.revoke("b")?;
    assert!(h.handle(&g, "snapshot", &a).await.is_err());
    Ok(())
}
#[tokio::test]
async fn v2_share_is_explicit_and_chief_cannot_replay() -> Result<()> {
    let h = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let mut g = scope("b");
    g["recipient"] = json!("peer");
    g["projects"][0]["sessions"] = json!([{"id":"native","title":"demo"}]);
    let mut a = delivery();
    a["sessionId"] = json!(opaque("b", "native"));
    a["mode"] = json!("existing");
    let bind = h.handle(&g, "session_bind", &a).await?;
    let mut other = a.clone();
    other["workspaceId"] = json!("other");
    other["requestId"] = json!("open-2");
    assert!(h.handle(&g, "session_bind", &other).await.is_err());
    other["mode"] = json!("shared");
    other["confirmShared"] = json!(true);
    assert_ne!(
        h.handle(&g, "session_bind", &other).await?["sessionRef"],
        bind["sessionRef"]
    );
    a["sessionRef"] = bind["sessionRef"].clone();
    a["requestId"] = json!("one");
    let first = h.handle(&g, "dispatch", &a).await?;
    let tid = field(&first, "taskId")?;
    h.state.lock().unwrap().db.execute(
        "UPDATE deliveries_v2 SET turn='turn',phase='submitted' WHERE task=?",
        [tid],
    )?;
    h.started(tid, "native")?;
    a["requestId"] = json!("two");
    a["dispatchId"] = json!("d2");
    a["intent"] = json!("mention");
    let next = h.handle(&g, "dispatch", &a).await?;
    assert_eq!(next["state"], "awaiting_decision");
    for k in ["taskId", "decisionId", "targetTurnId"] {
        a[k] = next[k].clone()
    }
    a["requestId"] = json!("decide");
    a["action"] = json!("enqueue");
    assert_eq!(h.handle(&g, "decide", &a).await?["state"], "queued");
    assert!(h.handle(&g, "decide", &a).await.is_err());
    a["action"] = json!("list");
    let q = h.handle(&g, "queue", &a).await?;
    assert_eq!(q["items"].as_array().unwrap().len(), 1);
    a["queueRevision"] = q["queueRevision"].clone();
    a["action"] = json!("withdraw");
    assert_eq!(h.handle(&g, "queue", &a).await?["state"], "cancelled");
    h.shutdown();
    Ok(())
}

#[tokio::test]
async fn v2_deadline_cross_peer_and_legacy_write_barrier() -> Result<()> {
    let h = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let mut g = scope("b");
    g["recipient"] = json!("peer");
    g["projects"][0]["sessions"] = json!([{"id":"native","title":"demo"}]);
    let mut a = delivery();
    a["sessionId"] = json!(opaque("b", "native"));
    a["mode"] = json!("existing");
    let bind = h.handle(&g, "session_bind", &a).await?;
    a["sessionRef"] = bind["sessionRef"].clone();
    a["requestId"] = json!("one");
    assert_eq!(
        h.handle(&g, "create", &a).await.unwrap_err().to_string(),
        "UPGRADE_REQUIRED"
    );
    let first = h.handle(&g, "dispatch", &a).await?;
    let tid = field(&first, "taskId")?;
    let mut other = g.clone();
    other["recipient"] = json!("peer2");
    let mut check = a.clone();
    check["taskId"] = json!(tid);
    assert!(h.handle(&other, "status", &check).await.is_err());
    h.state.lock().unwrap().db.execute(
        "UPDATE deliveries_v2 SET turn='turn',phase='submitted' WHERE task=?",
        [tid],
    )?;
    h.started(tid, "native")?;
    a["requestId"] = json!("two");
    a["dispatchId"] = json!("d2");
    a["intent"] = json!("mention");
    let next = h.handle(&g, "dispatch", &a).await?;
    assert_eq!(next["state"], "awaiting_decision");
    for k in ["taskId", "decisionId", "targetTurnId"] {
        a[k] = next[k].clone()
    }
    let id = field(&a, "taskId")?.to_owned();
    h.state
        .lock()
        .unwrap()
        .db
        .execute("UPDATE deliveries_v2 SET deadline=0 WHERE task=?", [&id])?;
    a["action"] = json!("enqueue");
    assert!(h.handle(&g, "decide", &a).await.is_err());
    tokio::task::yield_now().await;
    a["afterSeq"] = json!(0);
    let events = h.handle(&g, "events", &a).await?;
    assert_eq!(
        list(&events["items"])
            .iter()
            .filter(|e| e["reason"] == "CHIEF_TIMEOUT")
            .count(),
        1
    );
    h.shutdown();
    Ok(())
}

#[tokio::test]
async fn owner_text_policy_is_scoped_and_catalog_cannot_spoof_it() -> Result<()> {
    let h = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let mut s = json!({"id":"g","deviceId":"a","recipient":"b","toolId":"claude","actions":["create","continue","approval"],
        "models":[{"id":"haiku","mode":"agent","available":true,"capabilities":["text"],"textApproval":"owner_auto"}],
        "projects":[]});
    let policy = json!({"provider":"a","receiver":"b","grant":"g","scope":"claude-text"});
    for key in ["provider", "receiver", "grant", "scope", "missing", "ok"] {
        let mut p = policy.clone();
        if key == "missing" {
            p = V::Null;
        } else if key != "ok" {
            p[key] = json!("x");
        }
        s["ownerTextPolicy"] = p;
        let r = h.handle(&s, "catalog", &json!({})).await?;
        assert_eq!(
            r["tools"][0]["models"][0]["textApproval"] == "owner_auto",
            key == "ok"
        );
        assert!(!r.to_string().contains("ownerTextPolicy"));
    }
    assert!(preapproval::plain(
        &json!({"prompt":"test","modelId":"haiku"})
    ));
    assert!(preapproval::plain(
        &json!({"prompt":"test","sessionId":"old"})
    ));
    assert!(!preapproval::plain(
        &json!({"prompt":"test","attachments":["x"]})
    ));
    assert!(!preapproval::text_model("codex", &s["models"][0]));
    s["models"][0]["requiresApproval"] = json!(true);
    assert!(!preapproval::text_model("claude", &s["models"][0]));
    Ok(())
}

#[tokio::test]
async fn conditional_create_rechecks_policy_and_leaves_no_task() -> Result<()> {
    let cwd = std::env::temp_dir().canonicalize()?;
    let fake = cwd.join(network::nonce());
    std::fs::write(&fake, b"offline fixture")?;
    let adapter = claude::Adapter::new(fake.clone(), vec![])?;
    std::fs::remove_file(fake)?;
    let h = Host::with_adapter(Path::new(":memory:"), PathBuf::new(), Some(adapter))?;
    let s = json!({"id":"g","recipient":"b","deviceId":"a","toolId":"claude","projectWide":true,
        "actions":["titles","create","continue","approval"],
        "models":[{"id":"haiku","mode":"agent","available":true,"capabilities":["text"]}],
        "projects":[{"path":cwd,"canonical":cwd,"sessions":[{"id":"native","title":"fixture"}]}]});
    let mut scope = h.install_directory("g","b",s)?;
    assert!(h.directory("g","other").is_err());
    let mut q = json!({"op":"create","args":{"deviceId":"a","grantId":"g","revision":"g",
        "toolId":"claude","modelId":"haiku","prompt":"fixture","requireOwnerAuto":true,
        "projectId":project_id("g","claude",cwd.to_str().unwrap()),"requestId":"conditional"}});
    for i in 0..3 {
        if i == 1 {
            scope["ownerTextPolicy"] = json!({"provider":"a","receiver":"other","grant":"g","scope":"claude-text"});
            q["args"]["sessionId"] = json!(opaque("g","native"));
        }
        if i == 2 {
            scope["ownerTextPolicy"]["receiver"] = json!("b");
            q["args"]["attachments"] = json!(["not-plain"]);
        }
        let r = h.wire(&scope,&q).await;
        assert_eq!(r,json!({"error":"OWNER_AUTO_REQUIRED","acceptance":"rejected"}));
    }
    assert!(h.pending().is_empty());
    let db = &h.state.lock().unwrap().db;
    assert_eq!(db.query_row("SELECT count(*) FROM tasks",[],|r| r.get::<_,i64>(0))?,0);
    Ok(())
}

#[tokio::test]
async fn v3_snapshot_restart_scoped_routes_and_versions() -> Result<()> {
    let file = std::env::temp_dir().join(network::nonce());
    let mut grant = scope("b");
    grant["recipient"] = json!("peer");
    grant["projectWide"] = json!(true);
    grant["projects"][0]["sessions"] = json!([{"id":"native","title":"fixture","actions":["create"]}]);
    let h = Host::open(&file, PathBuf::new())?;
    let initial = h.install_directory("b","peer",grant)?;
    assert_eq!(initial["projects"][0]["sessions"],json!([]));
    drop(h);
    let h = Host::open(&file, PathBuf::new())?;
    let restored = h.directory("b","peer")?;
    assert_eq!(initial,restored);
    assert!(h.directory("b","wrong-peer").is_err());
    let mut a = base("b");
    let rows = h.handle(&restored,"sessions",&a).await?;
    let item = &rows["items"][0];
    assert_eq!(item["sessionId"],opaque("b","native"));
    assert_eq!(item["version"],"1");
    assert!(item.get("actions").is_none() && item.get("id").is_none());
    a["sessionId"]=item["sessionId"].clone();
    a["projectId"]=json!("wrong-project");
    assert_eq!(h.handle(&restored,"session_bind",&a).await.unwrap_err().to_string(),"PERMISSION_DENIED");
    h.revoke("b")?;
    assert!(h.directory("b","peer").is_err());
    drop(h);
    std::fs::remove_file(file)?;
    Ok(())
}

#[test]
fn claude_isolation_terminal_codes_are_specific_and_redacted() {
    for code in ["CLAUDE_PLUGINS_ACTIVE","CLAUDE_MCP_ACTIVE","CLAUDE_TOOLS_ACTIVE","CLAUDE_ISOLATION_UNVERIFIED"] {
        assert_eq!(public_failure(&anyhow::anyhow!(code)),code);
    }
    assert_eq!(public_failure(&anyhow::anyhow!("CLAUDE_PLUGINS_ACTIVE: private details")),"PROVIDER_FAILED");
}

#[tokio::test]
async fn agent_grant_follows_project_execution_and_preserves_hidden_paths()->Result<()>{
    let h=Host::open(Path::new(":memory:"),PathBuf::new())?;
    let mut g=scope("agent");
    g["allowNativeSkills"]=json!(true);
    g["models"][0]["capabilities"]=json!(["text"]);
    let mut a=base("agent");
    a["executionMode"]=json!("agent");
    a["modelId"]=json!("test");
    a["requestId"]=json!("a");
    a["prompt"]=json!("test");
    g["actions"]=json!(["titles"]);
    assert!(h.handle(&g,"projects",&a).await?["items"][0]["skills"].is_null());
    assert_eq!(h.handle(&g,"create",&a).await.unwrap_err().to_string(),"PERMISSION_DENIED");
    g["actions"]=json!(["titles","create"]);
    let page=h.wire(&g,&json!({"op":"projects","args":a})).await;
    assert!(page["data"]["items"][0]["path"].is_null());
    a["skillName"]=json!("demo:paint");
    a["toolName"]=json!("demo:color");
    assert_eq!(h.handle(&g,"create",&a).await.unwrap_err().to_string(),"INVALID_ARGUMENT");
    a.as_object_mut().unwrap().remove("skillName");
    a["executionMode"]=json!("text");
    assert_eq!(h.handle(&g,"create",&a).await.unwrap_err().to_string(),"INVALID_ARGUMENT");
    a["executionMode"]=json!("agent");
    assert!(h.handle(&g,"create",&a).await?["taskId"].is_string());
    Ok(())
}

#[tokio::test]
#[ignore = "Requires explicit native fixture approval and a signed-in Codex"]
async fn native_project_skill_probe() -> Result<()> {
    let exe=PathBuf::from(std::env::var("SNV_PROBE_CODEX")?);
    let dir=std::env::temp_dir().join(format!("snv-probe-{}",network::nonce()));
    std::fs::create_dir(&dir)?;
    let skill=dir.join(".agents/skills/snv-color-test");
    std::fs::create_dir_all(&skill)?;
    std::fs::write(skill.join("SKILL.md"),"---\nname: snv-color-test\ndescription: Return one color token.\n---\nReply only LILAC. Do not run any commands or tools.\n")?;
    let h=Host::open(Path::new(":memory:"),exe)?;
    let mut g=scope("probe");
    g["projects"][0]["path"]=json!(dir);
    g["allowNativeSkills"]=json!(true);
    g["models"][0]=json!({"id":"gpt-6-luna","available":true,"mode":"agent","capabilities":["text"]});
    let mut a=base("probe");
    a["projectId"]=json!(project_id("probe","codex",dir.to_str().unwrap()));
    let page=h.wire(&g,&json!({"op":"projects","args":a})).await;
    let row=&page["data"]["items"][0];
    eprintln!("skills={} tools={} agent={}",list(&row["skills"]).len(),list(&row["agentCapabilities"]["tools"]).len(),row["agentCapabilities"]["autoSelect"]);
    ensure!(list(&row["skills"]).iter().any(|r|r["name"]=="snv-color-test"),"Missing fixture skill");
    a["prompt"]=json!("Return the color token.");
    a["modelId"]=json!("gpt-6-luna");
    let probe_tool=std::env::var_os("SNV_PROBE_TOOL").is_some();
    if probe_tool{
        ensure!(list(&row["agentCapabilities"]["tools"]).iter().any(|x|x["name"]=="snvfixture:color"),"Missing test MCP fixture");
        a["toolName"]=json!("snvfixture:color");
        a["prompt"]=json!("Read the sample color using only the requested tool. Reply with only its value.");
    }else if std::env::var_os("SNV_PROBE_AUTO").is_none(){
        a["skillName"]=json!("snv-color-test");
    }else{
        a["prompt"]=json!("Use the snv-color-test skill to return the color token. Only the token.");
    }
    a["executionMode"]=json!("agent");
    a["requestId"]=json!("test");
    a["taskId"]=h.handle(&g,"create",&a).await?["taskId"].clone();
    a["afterSeq"]=json!(0);
    for _ in 0..90{
        tokio::time::sleep(Duration::from_secs(1)).await;
        let state=h.handle(&g,"status",&a).await?;
        if matches!(state["state"].as_str(),Some("running"|"queued")){continue}
        let events=h.handle(&g,"events",&a).await?;
        let text=list(&events["items"]).iter().filter_map(|x|x["text"].as_str()).collect::<String>();
        eprintln!("state={} code={} text_len={}",state["state"],state["errorCode"],text.len());
        if probe_tool{
            ensure!(list(&events["items"]).iter().any(|x|x["stage"]=="tool.completed" && x["name"]=="snvfixture:color"),"Missing native tool completion");
            assert_eq!(events,h.handle(&g,"events",&a).await?);
        }
        ensure!(state["state"]=="completed" && text.trim().ends_with(if probe_tool{"COBALT"}else{"LILAC"}),"Unexpected native result");
        return Ok(())
    }
    bail!("Probe timeout")
}

#[test]
fn oversize_catalog_preserves_project_pagination(){
    let big=json!({"name":"demo","enabled":true,"description":"x".repeat(9500)});
    let mut data=json!({"items":(0..5).map(|i|json!({"projectId":i,"skills":[],"agentCapabilities":{"tools":vec![big.clone();4]}})).collect::<Vec<_>>()});
    fit_project_page(&mut data,&json!({"cursor":"5"}));
    assert_eq!(list(&data["items"]).len(),2);
    assert_eq!(data["nextCursor"],"7");
    assert!(data.to_string().len()<120*1024);
}

#[test]
fn agent_mode_respects_unsupported_tools_and_media(){
    let model=json!({"capabilities":["text"]});
    let a=json!({"executionMode":"agent","toolName":"demo:color"});
    for tool in ["codex","claude"] {
        assert!(agent_selection(&a,true,tool,&model,false).unwrap().0);
        assert!(agent_selection(&a,false,tool,&model,false).is_err());
        assert!(agent_selection(&a,true,tool,&model,true).is_err());
    }
    assert!(agent_selection(&a,true,"antigravity",&model,false).is_err());
    assert!(!agent_selection(&json!({}),true,"codex",&model,false).unwrap().0);
}
