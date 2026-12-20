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
