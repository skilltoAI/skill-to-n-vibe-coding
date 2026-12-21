use super::*;
use tempfile::TempDir;
fn host() -> Result<Arc<Host>> {
    Host::open(Path::new(":memory:"), PathBuf::new())
}
fn scope(d: &TempDir, id: &str) -> V {
    let root = d.path().canonicalize().unwrap();
    json!({"id":id,"deviceId":"123456789","recipient":"987654321","name":"Codex","toolId":"codex",
 "management":["project.register","project.update","project.unshare","session.hide","session.rename","session.archive","session.restore"],
 "actions":["titles","continue"],"models":[],"projects":[{"path":root,"canonical":root,"sessions":[{"id":"native-a","title":"Demo"}]}]})
}
fn request(s: &V, op: &str) -> V {
    json!({"deviceId":s["deviceId"],"grantId":s["id"],"revision":s["id"],"requestId":network::nonce(),"operation":op,"toolId":"codex","expectedVersion":"1",
 "projectId":opaque(s["id"].as_str().unwrap(),s["projects"][0]["path"].as_str().unwrap())})
}
async fn fail(h: &Arc<Host>, s: &V, op: &str, a: &V, expected: &str) {
    let err = h.wire(s, &json!({"op":op,"args":a})).await;
    assert_eq!(err["error"], expected);
    if matches!(op,"dispatch"|"create"){assert_eq!(err["acceptance"],"rejected");}
}
#[tokio::test]
async fn project_cas_replay_and_tombstone() -> Result<()> {
    let d = TempDir::new()?;
    let s = scope(&d, "grant-a");
    let h = host()?;
    let mut a = request(&s, "project.update");
    a["name"] = json!("Label");
    let mut b = a.clone();
    b["requestId"] = json!("race");
    let (x, y) = tokio::join!(h.handle(&s, "manage", &a), h.handle(&s, "manage", &b));
    assert!(x.is_ok() ^ y.is_ok());
    let (winner, loser) = if x.is_ok() { (&a, &b) } else { (&b, &a) };
    let saved = h.handle(&s, "manage", winner).await?;
    assert_eq!(saved["version"], "2");
    fail(&h, &s, "manage", loser, "VERSION_CONFLICT").await;
    let mut diff = winner.clone();
    diff["name"] = json!("Changed");
    fail(&h, &s, "manage", &diff, "IDEMPOTENCY_CONFLICT").await;
    assert_eq!(
        h.handle(&s, "projects", &a).await?["items"][0]["name"],
        "Label"
    );
    let mut rm = request(&s, "project.unshare");
    rm["expectedVersion"] = json!("2");
    h.handle(&s, "manage", &rm).await?;
    assert!(d.path().exists());
    assert_eq!(h.handle(&s, "manage", &rm).await?["shared"], false);
    assert_eq!(
        h.handle(&s, "catalog", &json!({})).await?["tools"][0]["projectCount"],
        0
    );
    assert_eq!(h.handle(&s, "projects", &a).await?["items"], json!([]));
    fail(&h, &s, "sessions", &a, "PERMISSION_DENIED").await;
    let other = scope(&d, "grant-b");
    assert_eq!(
        h.handle(&other, "catalog", &json!({})).await?["tools"][0]["projectCount"],
        1
    );
    fail(&h, &other, "manage", &a, "AUTH_CHANGED").await;
    h.revoke("grant-a")?;
    fail(&h, &s, "manage", &rm, "AUTH_CHANGED").await;
    Ok(())
}
#[tokio::test]
async fn folder_refs_are_scoped_one_use_and_expire() -> Result<()> {
    let d = TempDir::new()?;
    let h = host()?;
    let mut s = scope(&d, "a");
    let mut folders = vec![];
    for i in 0..7 {
        let path = d.path().canonicalize()?.join(format!("folder-{i}"));
        std::fs::create_dir(&path)?;
        folders.push(json!({"path":path,"canonical":path.canonicalize()?,"seed":network::nonce(),"expiresAt":(now()+300)*1000}));
    }
    s["folders"] = json!(folders);
    let mut a = request(&s, "project.folders");
    a.as_object_mut().unwrap().remove("projectId");
    let page = h.handle(&s, "manage", &a).await?;
    assert_eq!(list(&page["items"]).len(), 5);
    assert!(!page.to_string().contains("path"));
    a["cursor"] = page["nextCursor"].clone();
    assert_eq!(list(&h.handle(&s, "manage", &a).await?["items"]).len(), 2);
    a["operation"] = json!("project.register");
    a["name"] = json!("Alpha");
    a["folderRef"] = page["items"][0]["folderRef"].clone();
    let mut other = s.clone();
    other["id"] = json!("b");
    let mut foreign = a.clone();
    foreign["grantId"] = json!("b");
    foreign["revision"] = json!("b");
    fail(&h, &other, "manage", &foreign, "PERMISSION_DENIED").await;
    let mut expired = s.clone();
    expired["folders"][0]["expiresAt"] = json!(0);
    fail(&h, &expired, "manage", &a, "FOLDER_EXPIRED").await;
    a["requestId"] = json!("register");
    let saved = h.handle(&s, "manage", &a).await?;
    assert_eq!(h.handle(&s, "manage", &a).await?, saved);
    assert_eq!(
        h.handle(&s, "catalog", &json!({})).await?["tools"][0]["projectCount"],
        2
    );
    a["requestId"] = json!("again");
    fail(&h, &s, "manage", &a, "ALREADY_EXISTS").await;
    let mut unsafe_args = a.clone();
    unsafe_args["path"] = json!("C:/bad");
    fail(&h, &s, "manage", &unsafe_args, "INVALID_ARGUMENT").await;
    Ok(())
}
#[tokio::test]
async fn hidden_native_and_task_cannot_reappear() -> Result<()> {
    let d = TempDir::new()?;
    let s = scope(&d, "a");
    let h = host()?;
    let mut a = request(&s, "session.hide");
    a["sessionId"] = json!(opaque("a", "task-native"));
    let path = s["projects"][0]["path"].as_str().unwrap();
    h.state.lock().unwrap().db.execute(
        "INSERT INTO tasks VALUES('t','a',?,'task-native',1,'fp','running')",
        [path],
    )?;
    fail(&h, &s, "manage", &a, "SESSION_BUSY").await;
    h.state
        .lock()
        .unwrap()
        .db
        .execute("UPDATE tasks SET state='completed'", [])?;
    a["requestId"] = json!("hide");
    h.handle(&s, "manage", &a).await?;
    assert_eq!(list(&h.handle(&s, "sessions", &a).await?["items"]).len(), 1);
    fail(&h, &s, "create", &a, "PERMISSION_DENIED").await;
    a["taskId"] = json!("t");
    a["afterSeq"] = json!(0);
    for op in ["events", "status", "artifacts", "cancel"] {
        fail(&h, &s, op, &a, "PERMISSION_DENIED").await
    }
    a.as_object_mut().unwrap().remove("taskId");
    a.as_object_mut().unwrap().remove("afterSeq");
    a["requestId"] = json!("hide-explicit");
    a["sessionId"] = json!(opaque("a", "native-a"));
    h.handle(&s, "manage", &a).await?;
    assert_eq!(h.handle(&s, "sessions", &a).await?["items"], json!([]));
    Ok(())
}
#[tokio::test]
async fn legacy_scope_and_missing_cli_never_enable_native_mutation() -> Result<()> {
    let d = TempDir::new()?;
    let mut s = scope(&d, "a");
    let h = host()?;
    let mut a = request(&s, "capabilities");
    a["sessionId"] = json!(opaque("a", "native-a"));
    let cs = h.handle(&s, "manage", &a).await?;
    assert_eq!(
        cs["operations"],
        json!(["desktop.attachSession", "session.hide"])
    );
    a["operation"] = json!("desktop.attachSession");
    assert_eq!(
        h.handle(&s, "manage", &a).await?["status"],
        "manual_required"
    );
    a["operation"] = json!("session.delete");
    fail(&h, &s, "manage", &a, "UNSUPPORTED").await;
    s.as_object_mut().unwrap().remove("management");
    a["operation"] = json!("session.rename");
    fail(&h, &s, "manage", &a, "PERMISSION_DENIED").await;
    a["operation"] = json!("project.unshare");
    fail(&h, &s, "manage", &a, "PERMISSION_DENIED").await;
    Ok(())
}
#[tokio::test]
async fn restore_requires_new_explicit_grant() -> Result<()> {
    let d = TempDir::new()?;
    let s = scope(&d, "a");
    let h = host()?;
    h.state
        .lock()
        .unwrap()
        .db
        .execute("INSERT INTO restored_threads VALUES('native-a',2000)", [])?;
    let a = request(&s, "capabilities");
    assert_eq!(h.handle(&s, "sessions", &a).await?["items"], json!([]));
    let mut fresh = scope(&d, "new");
    fresh["issuedAt"] = json!(3000);
    let fresh_args = request(&fresh, "capabilities");
    assert_eq!(
        list(&h.handle(&fresh, "sessions", &fresh_args).await?["items"]).len(),
        1
    );
    Ok(())
}
#[cfg(unix)]
#[test]
fn links_are_never_accepted() -> Result<()> {
    let d = TempDir::new()?;
    let alias = d.path().join("alias");
    std::os::unix::fs::symlink(d.path(), &alias)?;
    assert!(canonical_dir(alias.to_str().unwrap()).is_err());
    Ok(())
}

#[tokio::test]
async fn project_wide_two_holders_share_sessions_not_request_ids() -> Result<()> {
    let d = TempDir::new()?;
    let mut a = scope(&d, "shared");
    a["projectWide"] = json!(true);
    let h = host()?;
    let mut b = a.clone();
    b["recipient"] = json!("111111111");
    let target = request(&a, "project.update");
    let mut rename = target.clone();
    rename["name"] = json!("First");
    h.handle(&a, "manage", &rename).await?;
    rename["name"] = json!("Second");
    rename["expectedVersion"] = json!("2");
    h.handle(&b, "manage", &rename).await?;
    assert_eq!(
        h.handle(&a, "projects", &target).await?["items"][0]["name"],
        "Second"
    );
    let path = field(&a["projects"][0], "path")?;
    {
        let s = h.state.lock().unwrap();
        for i in 0..6 {
            s.db.execute(
                "INSERT INTO tasks VALUES(?, 'shared', ?, ?, ?, 'fp', 'running')",
                params![format!("task-{i}"), path, format!("native-{i}"), i],
            )?;
            s.db.execute(
                "INSERT INTO task_actor VALUES(?,?)",
                params![
                    format!("task-{i}"),
                    if i % 2 == 0 { "987654321" } else { "111111111" }
                ],
            )?;
        }
    }
    let first = h.handle(&b, "sessions", &target).await?;
    assert_eq!(list(&first["items"]).len(), 5);
    let mut next = target.clone();
    next["cursor"] = first["nextCursor"].clone();
    assert_eq!(
        list(&h.handle(&a, "sessions", &next).await?["items"]).len(),
        2
    );
    h.disconnect("shared", "987654321")?;
    {
        let s = h.state.lock().unwrap();
        assert_eq!(
            s.db.query_row(
                "SELECT count(*) FROM tasks WHERE state='running'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            3
        );
    }
    next["projectId"] = json!("other");
    fail(&h, &b, "sessions", &next, "PERMISSION_DENIED").await;
    Ok(())
}
