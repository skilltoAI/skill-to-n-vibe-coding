//! Stdio only. Never forward raw RPC messages, provider errors, credentials or reasoning.
use super::*;
pub mod skills;
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};

pub(super) struct Rpc {
    _child: Child,
    partial: Vec<u8>,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}
impl Rpc {
    async fn open(exe: &Path) -> Result<Self> {
        Self::open_mode(exe, false).await
    }
    async fn open_mode(exe: &Path, image: bool) -> Result<Self> {
        Self::spawn_mode(exe,image,None).await
    }
    async fn spawn_mode(exe:&Path,image:bool,agent_dir:Option<&Path>)->Result<Self>{
        ensure!(exe.is_absolute() && exe.is_file(), "UNSUPPORTED");
        let mut cmd = Command::new(exe);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        cmd.args(["app-server","--listen","stdio://"]);
        if agent_dir.is_none(){cmd.args([
            "-c",
            "features.apps=false",
            "-c",
            "features.shell_tool=false",
            "-c",
            "features.unified_exec=false",
            "-c",
            if image {
                "features.image_generation=true"
            } else {
                "features.image_generation=false"
            },
            "-c",
            "features.shell_snapshot=false",
            "-c",
            "features.hooks=false",
            "-c",
            "features.plugins=false",
            "-c",
            "features.memories=false",
            "-c",
            "features.multi_agent=false",
            "-c",
            "web_search=\"disabled\"",
        ]);}else{cmd.args(["-c","features.image_generation=false"]);}
        cmd.env_remove("SNV_HAPPY_SESSION")
        .env_remove("OPENAI_BASE_URL")
        .env_remove("SNV_BINDING")
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY")
        .env_remove("CODEX_THREAD_ID")
        .env_remove("CODEX_SESSION_ID")
        .current_dir(agent_dir.map(Path::to_owned).unwrap_or_else(std::env::temp_dir))
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        let mut child = cmd.spawn()?;
        let mut rpc = Self {
            partial: vec![],
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            _child: child,
        };
        rpc.request(
            1,
            "initialize",
            json!({"clientInfo":{"name":"snv_vibe","version":"1.0"}}),
        )
        .await?;
        rpc.send(json!({"method":"initialized","params":{}}))
            .await?;
        Ok(rpc)
    }
    async fn send(&mut self, v: V) -> Result<()> {
        self.input.write_all(format!("{v}\n").as_bytes()).await?;
        self.input.flush().await?;
        Ok(())
    }
    async fn next(&mut self) -> Result<V> {
        let line = &mut self.partial;
        loop {
            let b = self.output.fill_buf().await?;
            ensure!(!b.is_empty(), "OUTCOME_UNKNOWN");
            let len = b
                .iter()
                .position(|c| *c == b'\n')
                .map_or(b.len(), |i| i + 1);
            ensure!(line.len() + len <= 24 * 1024 * 1024, "RESPONSE_TOO_LARGE");
            line.extend_from_slice(&b[..len]);
            self.output.consume(len);
            if line.last() == Some(&b'\n') {
                break;
            }
        }
        let msg: V = serde_json::from_slice(line)?;
        line.clear();
        // No agent-initiated request can obtain authority through this adapter.
        if msg["method"].is_string() && !msg["id"].is_null() {
            self.send(json!({"id":msg["id"],"error":{"code":-32601,"message":"not permitted"}}))
                .await?;
            bail!("PERMISSION_DENIED")
        }
        Ok(msg)
    }
    async fn request(&mut self, id: i64, method: &str, params: V) -> Result<V> {
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        loop {
            let mut v = self.next().await?;
            if v["id"] == id {
                if method == "getAuthStatus" && v["error"]["code"] == -32601 {
                    bail!("CODEX_AUTH_METHOD_UNSUPPORTED");
                }
                ensure!(v["error"].is_null(), "PROVIDER_FAILED");
                return Ok(v["result"].take());
            }
        }
    }
    async fn signed_in(&mut self) -> Result<bool> {
        // account/read may require an online workspace lookup even for a local login.
        // Only fall back for older servers without the status method.
        let status = self.request(2, "getAuthStatus",
            json!({"includeToken":false,"refreshToken":false})).await;
        match status {
            Ok(v) => chatgpt_status(&v),
            Err(e) if e.to_string() == "CODEX_AUTH_METHOD_UNSUPPORTED" => {
                let v = self.request(102, "account/read", json!({"refreshToken":false})).await?;
                Ok(v["account"]["type"] == "chatgpt")
            }
            Err(e) => Err(e),
        }
    }
}

fn chatgpt_status(v: &V) -> Result<bool> {
    let method = v.get("authMethod").context("CODEX_AUTH_UNKNOWN")?;
    ensure!(method.is_null() || method.is_string(), "CODEX_AUTH_UNKNOWN");
    Ok(method == "chatgpt")
}

#[test]
fn only_explicit_chatgpt_status_enables_execution() {
    assert!(chatgpt_status(&json!({"authMethod":"chatgpt"})).unwrap());
    for v in [json!(null), json!("apikey"), json!("other")] {
        assert!(!chatgpt_status(&json!({"authMethod":v})).unwrap());
    }
    assert!(chatgpt_status(&json!({})).is_err());
    assert!(chatgpt_status(&json!({"authMethod":true})).is_err());
}

// Use the installed binary's advertised protocol, never the receiver's schema.
pub(super) async fn management_methods(exe: &Path) -> HashSet<String> {
    async fn probe(exe: &Path) -> Result<HashSet<String>> {
        ensure!(exe.is_absolute() && exe.is_file(), "UNSUPPORTED");
        let tmp = tempfile::tempdir()?;
        let mut cmd = Command::new(exe);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let status = cmd
            .args(["app-server", "generate-json-schema", "--out"])
            .arg(tmp.path())
            .current_dir(tmp.path())
            .env_remove("SNV_BINDING")
            .env_remove("SNV_LAB_ID")
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::null())
            .status()
            .await?;
        ensure!(status.success(), "UNSUPPORTED");
        let schema: V =
            serde_json::from_slice(&std::fs::read(tmp.path().join("ClientRequest.json"))?)?;
        let methods: HashSet<_> = list(&schema["oneOf"])
            .iter()
            .flat_map(|v| list(&v["properties"]["method"]["enum"]))
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect();
        ensure!(methods.contains("thread/read"), "UNSUPPORTED");
        Ok(methods)
    }
    tokio::time::timeout(Duration::from_secs(6), probe(exe))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
}

pub(super) fn index() -> Result<Connection> {
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|p| p.join(".codex")))
        .context("UNSUPPORTED")?;
    ensure!(home.is_absolute(), "UNSUPPORTED");
    let db = Connection::open_with_flags(
        home.join("state_5.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .context("UNSUPPORTED")?;
    db.busy_timeout(Duration::from_millis(250))?;
    Ok(db)
}
pub(super) fn summary(db: &Connection, path: &str, id: &str) -> Result<(bool, Option<String>)> {
    let (cwd, archived, title): (String, bool, Option<String>) = db.query_row(
        "SELECT cwd,archived,substr(name,1,96) FROM threads WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    ensure!(
        Path::new(&cwd).canonicalize()? == Path::new(path).canonicalize()?,
        "PERMISSION_DENIED"
    );
    Ok((
        archived,
        title.filter(|t| {
            let lower = t.to_lowercase();
            !t.trim().is_empty()
                && !t.chars().any(char::is_control)
                && ![
                    "sk-",
                    "bearer ",
                    "token=",
                    "api_key=",
                    "password=",
                    "-----begin",
                    "://",
                ]
                .iter()
                .any(|s| lower.contains(s))
                && !t.split_whitespace().any(|w| w.len() > 32 && w.is_ascii())
        }),
    ))
}
fn metadata(path: &str, id: &str, check_children: bool) -> Result<(bool, Option<String>)> {
    let db = index()?;
    let (cwd, archived, name): (String, bool, Option<String>) = db
        .query_row(
            "SELECT cwd,archived,name FROM threads WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .context("UNSUPPORTED")?;
    ensure!(
        Path::new(&cwd).canonicalize()? == canonical_dir(path)?,
        "PERMISSION_DENIED"
    );
    if check_children {
        let children:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM thread_spawn_edges WHERE parent_thread_id=?1)
 OR EXISTS(SELECT 1 FROM threads WHERE attached_thread_parent_id=?1 OR
 CASE WHEN json_valid(source) THEN json_extract(source,'$.subagent.thread_spawn.parent_thread_id')=?1 ELSE 0 END)",[id],|r|r.get(0)).context("UNSUPPORTED")?;
        ensure!(!children, "UNSUPPORTED");
    }
    Ok((archived, name))
}
pub(super) fn native_check(path: &str, id: &str, op: &str) -> Result<()> {
    let (archived, _) = metadata(path, id, op != "session.rename")?;
    ensure!(archived == (op == "session.restore"), "VERSION_CONFLICT");
    Ok(())
}
pub(super) async fn mutate(
    host: &Host,
    g: &str,
    path: &str,
    id: &str,
    op: &str,
    method: &str,
    name: Option<&str>,
) -> Result<()> {
    native_check(path, id, op)?;
    let mut rpc = Rpc::open(&host.exe).await?;
    let info = rpc
        .request(
            2,
            "thread/read",
            json!({"threadId":id,"includeTurns":false}),
        )
        .await
        .context("UNSUPPORTED")?;
    let thread = &info["thread"];
    ensure!(
        thread["id"] == id
            && Path::new(field(thread, "cwd")?).canonicalize()? == canonical_dir(path)?,
        "PERMISSION_DENIED"
    );
    ensure!(
        matches!(
            thread["status"]["type"].as_str(),
            Some("notLoaded" | "idle")
        ),
        "SESSION_BUSY"
    );
    let mut args = json!({"threadId":id});
    if let Some(n) = name {
        args["name"] = json!(n);
    }
    native_check(path, id, op)?;
    ensure!(
        !host.state.lock().unwrap().revoked.contains(g),
        "AUTH_CHANGED"
    );
    rpc.request(3, method, args)
        .await
        .context("OUTCOME_UNKNOWN")?;
    for _ in 0..8 {
        if let Ok((archived, title)) = metadata(path, id, false)
            && archived == (op == "session.archive")
            && name.is_none_or(|n| title.as_deref() == Some(n))
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    bail!("OUTCOME_UNKNOWN")
}

pub async fn models(exe: &Path) -> Result<Vec<V>> {
    tokio::time::timeout(Duration::from_secs(18),async{
        let mut rpc=Rpc::open(exe).await?;
        let auth=rpc.signed_in().await;
        let available=matches!(auth,Ok(true));
        let mut models=vec![];
        let mut default_model=None;
        let mut cursor=V::Null;
        for n in 0..8{
            let page=rpc.request(3+n,"model/list",json!({"limit":100,"cursor":cursor})).await?;
            for m in list(&page["data"]){
                if m["hidden"]==true {continue;}
                let id=field(m,"model")?;
                if id==native_image::ID {continue;}
                if m["isDefault"]==true {default_model=Some(id.to_owned());}
                models.push(json!({"id":id,"source":"builtin","name":m["displayName"].as_str().unwrap_or(id),"mode":"agent","available":available,"evidence":"model/list","supportedReasoningEfforts":super::effort_levels(&m["supportedReasoningEfforts"],"reasoningEffort"),"capabilities":["text"],"inputModalities":m["inputModalities"]}));
            }
            ensure!(page["data"].is_array(), "CODEX_MODEL_LIST_INVALID");
            cursor=page["nextCursor"].clone();
            if cursor.is_null(){break}
        }
        if !available {
            for m in &mut models {
                m["availabilityError"]=json!(if auth.is_err() {"CODEX_AUTH_UNKNOWN"} else {"LOGIN_REQUIRED"});
            }
        }
        if available && let Some(base)=default_model
            && let Ok(Ok(caps))=tokio::time::timeout(Duration::from_secs(3),rpc.request(12,"modelProvider/capabilities/read",json!({}))).await
            && caps["imageGeneration"]==true {
            models.push(json!({"id":native_image::ID,"name":"Codex · Image Generation","baseModelId":base,"source":"builtin","capabilities":["image"],"mode":"agent","available":true,"requiresApproval":true,"evidence":"modelProvider/capabilities/read"}));
        }
        Ok(models)
    }).await?
}

async fn prepare<T>(
    host: &Host,
    id: &str,
    stage: &str,
    code: &'static str,
    seconds: u64,
    work: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    host.emit(id, json!({"type":"progress","stage":stage}))?;
    tokio::time::timeout(Duration::from_secs(seconds), work)
        .await
        .context(code)?
}

pub(super) async fn run(
    host: &Host,
    id: &str,
    exe: &Path,
    cwd: &Path,
    model: &str,
    prompt: &str,
    native: Option<String>,
    effort: Option<&str>,
    skill: Option<&str>,
    agent:bool, target:Option<&str>,
) -> Result<()> {
    // macOS can block getcwd indefinitely while waiting for Documents access.
    // Check under the provider identity without reading files or emitting paths.
    #[cfg(target_os = "macos")]
    {
        let status = prepare(host, id, "codex_directory", "PROJECT_DIRECTORY_BLOCKED", 8, async {
            Command::new("/bin/pwd").arg("-P").current_dir(cwd)
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
                .kill_on_drop(true).status().await.context("PROJECT_DIRECTORY_BLOCKED")
        }).await?;
        ensure!(status.success(), "PROJECT_DIRECTORY_BLOCKED");
    }
    let scope = {
        let s = host.state.lock().unwrap();
        s.db.query_row(
            "SELECT g,coalesce(actor,'') FROM tasks LEFT JOIN task_actor ON task=id WHERE id=?",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?
    };
    let cache_key = |tid: &str| hash(&json!([scope, tid, cwd, model,agent]).to_string());
    let cached = native
        .as_deref()
        .and_then(|n| host.pool.lock().unwrap().remove(&cache_key(n)))
        .filter(|(t, _, _)| t.elapsed() < Duration::from_secs(300));
    let mut proof = None;
    let mut rpc = if let Some((_, rpc, session)) = cached {
        proof = Some(session);
        rpc
    } else {
        prepare(
            host,
            id,
            "codex_init",
            "CODEX_INIT_TIMEOUT",
            15,
            Rpc::spawn_mode(exe,false,agent.then_some(cwd)),
        )
        .await?
    };
    ensure!(
        prepare(
            host,
            id,
            "codex_account",
            "CODEX_ACCOUNT_TIMEOUT",
            15,
            rpc.signed_in()
        )
        .await?,
        "LOGIN_REQUIRED"
    );
    let mut input=vec![json!({"type":"text","text":prompt})];
    if let Some(name)=skill {
        input.push(skills::input(&mut rpc,cwd,name).await?);
    }
    let mut called=false;
    if let Some(name)=target {
        let (tools,_)=tokio::time::timeout(Duration::from_secs(16),skills::inventory(&mut rpc)).await.context("TOOL_UNAVAILABLE")?.context("TOOL_UNAVAILABLE")?;
        ensure!(tools.iter().any(|t|t["name"]==name),"TOOL_UNAVAILABLE");
        input[0]["text"]=json!(format!("Use tool {name} for the following request.\n{prompt}"));
    }
    let mut params=if agent {json!({"model":model,"cwd":cwd})}else{
    let cfg = prepare(
        host,
        id,
        "codex_config",
        "CODEX_CONFIG_TIMEOUT",
        15,
        rpc.request(3, "config/read", json!({"cwd":cwd,"includeLayers":false})),
    )
    .await?;
    let mut overrides = json!({"features.shell_snapshot":false,"features.apps":false,"features.shell_tool":false,"features.unified_exec":false,"features.multi_agent":false,"features.image_generation":false,"web_search":"disabled"});
    for name in cfg["config"]["mcp_servers"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
    {
        ensure!(
            name.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "UNSUPPORTED"
        );
        overrides[format!("mcp_servers.{name}.enabled")] = json!(false);
    }
    json!({"model":model,"cwd":cwd,"sandbox":"read-only","approvalPolicy":"untrusted","approvalsReviewer":"user","config":overrides,"developerInstructions":"Reply with text only. Do not use tools, files, commands, network or external actions. Never disclose secrets."})};
    let requested = native.clone();
    let method = if let Some(s) = native {
        params["threadId"] = json!(s);
        "thread/resume"
    } else {
        "thread/start"
    };
    let (stage, code) = if requested.is_some() {
        ("codex_resume", "CODEX_RESUME_TIMEOUT")
    } else {
        ("codex_start", "CODEX_START_TIMEOUT")
    };
    if let Some(tid) = requested.as_deref() {
        let info = prepare(
            host,
            id,
            "codex_check",
            code,
            15,
            rpc.request(
                6,
                "thread/read",
                json!({"threadId":tid,"includeTurns":false}),
            ),
        )
        .await?;
        ensure!(
            matches!(
                info["thread"]["status"]["type"].as_str(),
                Some("idle" | "notLoaded")
            ),
            "EXTERNAL_BUSY"
        );
        ensure!(
            info["thread"]["id"] == tid
                && Path::new(field(&info["thread"], "cwd")?).canonicalize()?
                    == cwd.canonicalize()?,
            "PERMISSION_DENIED"
        );
    }
    let session = if let Some(proof) = proof {
        proof
    } else {
        prepare(host, id, stage, code, 45, rpc.request(4, method, params)).await?
    };
    ensure!(
        session["model"] == model && (agent || (session["sandbox"]["type"]=="readOnly" && session["sandbox"]["networkAccess"] != true && session["approvalPolicy"]=="untrusted")),
        "UNSUPPORTED"
    );
    ensure!(
        Path::new(field(&session, "cwd")?).canonicalize()? == cwd.canonicalize()?,
        "PERMISSION_DENIED"
    );
    let tid = field(&session["thread"], "id")?;
    ensure!(
        requested.as_deref().is_none_or(|s| s == tid),
        "PERMISSION_DENIED"
    );
    {
        let mut s = host.state.lock().unwrap();
        ensure!(s.jobs.contains_key(id), "AUTH_CHANGED");
        let tx = s.db.transaction()?;
        tx.execute("UPDATE tasks SET native=? WHERE id=?", params![tid, id])?;
        tx.execute("UPDATE bindings_v2 SET native=? WHERE ref=(SELECT ref FROM deliveries_v2 WHERE task=?) AND native IS NULL",params![tid,id])?;
        v2::phase(&tx, id, "submitting")?;
        tx.commit()?;
    }
    let mut params=if agent {json!({"threadId":tid,"input":input})}else{json!({"threadId":tid,"input":input,"sandboxPolicy":{"type":"readOnly","networkAccess":false},"approvalPolicy":"untrusted","approvalsReviewer":"user"})};
    if let Some(level)=effort{params["effort"]=json!(level);}
    let start=rpc.request(5,"turn/start",params).await.context("SUBMISSION_UNKNOWN")?;
    let turn = field(&start["turn"], "id").context("SUBMISSION_UNKNOWN")?;
    {
        let s = host.state.lock().unwrap();
        ensure!(s.jobs.contains_key(id), "AUTH_CHANGED");
        s.db.execute(
            "UPDATE deliveries_v2 SET turn=? WHERE task=?",
            params![turn, id],
        )?;
        v2::phase(&s.db, id, "submitted")?;
    }
    host.started(id, tid)?;
    if let Some(name)=skill {host.emit(id,json!({"type":"progress","stage":"skill.selected","name":name,"toolCallId":turn}))?;}
    let (tx, mut corrections) = tokio::sync::mpsc::channel::<v2::Correction>(8);
    host.state
        .lock()
        .unwrap()
        .steering
        .insert(id.to_owned(), tx);
    let mut pending: HashMap<i64, tokio::sync::oneshot::Sender<bool>> = HashMap::new();
    let mut next_id = 100;
    let mut emitted = false;
    loop {
        let msg = tokio::select! {
            incoming=rpc.next()=>incoming.context("SUBMISSION_UNKNOWN")?,
            Some(c)=corrections.recv()=>{
                {
                    let s=host.state.lock().unwrap();
                    if !s.jobs.contains_key(&c.id)||!s.jobs.contains_key(id){continue}
                    v2::phase(&s.db,&c.id,"submitting")?;
                }
                next_id+=1;
                rpc.send(json!({"id":next_id,"method":"turn/steer","params":{"threadId":tid,"expectedTurnId":turn,"input":[{"type":"text","text":c.prompt}]}})).await.context("SUBMISSION_UNKNOWN")?;
                pending.insert(next_id,c.reply);continue
            }
        };
        if let Some(k) = msg["id"].as_i64()
            && let Some(sender) = pending.remove(&k)
        {
            let _ = sender.send(msg["error"].is_null() && msg["result"]["turnId"] == turn);
            continue;
        }
        let p = &msg["params"];
        if p["threadId"] != tid {
            continue;
        }
        if p["turnId"].is_string() && p["turnId"] != turn {
            continue;
        }
        match msg["method"].as_str().unwrap_or_default() {
            "item/agentMessage/delta" => {
                host.emit(id, json!({"type":"text","text":field(p,"delta")?}))?;
                emitted = true;
            }
            "item/completed" if p["item"]["type"] == "agentMessage" => {
                if !emitted {
                    host.emit(id, json!({"type":"text","text":field(&p["item"],"text")?}))?;
                }
                emitted = false;
            }
            "item/started"|"item/completed" if agent=>{
                let item=&p["item"];
                let kind=field(item,"type")?;
                if matches!(kind,"agentMessage"|"reasoning"|"userMessage"|"plan"|"contextCompaction"){continue}
                let name=if kind=="mcpToolCall"{format!("{}:{}",field(item,"server")?,field(item,"tool")?)}else{kind.to_owned()};
                if !skills::valid(&name){continue}
                let start=msg["method"]=="item/started";
                let failed=matches!(item["status"].as_str(),Some("failed"|"declined"|"cancelled")) || !item["error"].is_null() || item["result"]["isError"]==true;
                let stage=if start{"tool.started"}else if failed{"tool.failed"}else{"tool.completed"};
                if target==Some(name.as_str()) && !start && !failed && item["status"]=="completed"{called=true;}
                host.emit(id,json!({"type":"progress","stage":stage,"toolCallId":field(item,"id")?,"name":name}))?;
            }
            "item/started"
                if !matches!(
                    p["item"]["type"].as_str(),
                    Some(
                        "reasoning" | "agentMessage" | "userMessage" | "plan" | "contextCompaction"
                    )
                ) =>
            {
                bail!("PERMISSION_DENIED")
            }
            "turn/completed" if p["turn"]["id"] == turn => {
                ensure!(p["turn"]["status"] == "completed", "PROVIDER_FAILED");
                ensure!(target.is_none()||called,"TOOL_NOT_CALLED");
                let mut pool = host.pool.lock().unwrap();
                pool.retain(|_, (t, _, _)| t.elapsed() < Duration::from_secs(300));
                if pending.is_empty()
                    && pool.len() < 8
                    && host.state.lock().unwrap().jobs.contains_key(id)
                {
                    pool.insert(cache_key(tid),(tokio::time::Instant::now(),rpc,json!({"thread":{"id":tid},"cwd":session["cwd"],"model":session["model"],"approvalPolicy":session["approvalPolicy"],"sandbox":session["sandbox"]})));
                }
                return Ok(());
            }
            "error" if p["willRetry"] != true => bail!("PROVIDER_FAILED"),
            _ => {}
        }
    }
}

pub(super) async fn generate(
    host: &Host,
    id: &str,
    exe: &Path,
    base: &str,
    prompt: &str,
) -> Result<()> {
    // Never resume a text thread or use a shared project as the generation cwd.
    let dir = tempfile::tempdir()?;
    let cwd = dir.path().canonicalize()?;
    let mut rpc = Rpc::open_mode(exe, true).await?;
    ensure!(rpc.signed_in().await?, "LOGIN_REQUIRED");
    let caps = rpc
        .request(3, "modelProvider/capabilities/read", json!({}))
        .await?;
    ensure!(caps["imageGeneration"] == true, "UNSUPPORTED");
    let cfg = rpc
        .request(4, "config/read", json!({"cwd":cwd,"includeLayers":false}))
        .await?;
    let provider = &cfg["config"]["model_provider"];
    ensure!(
        (provider.is_null() || provider == "openai")
            && cfg["config"]["model_providers"]["openai"].is_null()
            && cfg["config"]["openai_base_url"].is_null(),
        "UNSUPPORTED"
    );
    let mut config = json!({"features.shell_snapshot":false,"features.apps":false,"features.shell_tool":false,"features.unified_exec":false,
        "features.multi_agent":false,"features.image_generation":true,"features.hooks":false,"features.plugins":false,
        "features.memories":false,"web_search":"disabled","notify":[]});
    for group in ["mcp_servers", "plugins"] {
        for name in cfg["config"][group]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys())
        {
            ensure!(
                name.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_@".contains(&b)),
                "UNSUPPORTED"
            );
            config[format!("{group}.{name}.enabled")] = json!(false);
        }
    }
    let session=rpc.request(5,"thread/start",json!({
        "model":base,"modelProvider":"openai","ephemeral":true,"cwd":cwd,
        "sandbox":"read-only","approvalPolicy":"untrusted","approvalsReviewer":"user","config":config,
        "developerInstructions":"Use only the built-in image generation tool once. Generate one PNG from text. Never access files or use any other tools, commands, integrations, or network actions."
    })).await?;
    ensure!(
        session["sandbox"]["type"] == "readOnly"
            && session["sandbox"]["networkAccess"] == false
            && session["approvalPolicy"] == "untrusted"
            && session["model"] == base
            && session["modelProvider"] == "openai"
            && session["thread"]["ephemeral"] == true
            && Path::new(field(&session, "cwd")?).canonicalize()? == cwd,
        "UNSUPPORTED"
    );
    let tid = field(&session["thread"], "id")?;
    {
        let mut s = host.state.lock().unwrap();
        ensure!(s.jobs.contains_key(id), "AUTH_CHANGED");
        Host::transition(&mut s, id, "running", None)?;
    }
    let start=rpc.request(6,"turn/start",json!({"threadId":tid,"input":[{"type":"text","text":prompt}],
        "sandboxPolicy":{"type":"readOnly","networkAccess":false},"approvalPolicy":"untrusted","approvalsReviewer":"user"})).await?;
    let turn = field(&start["turn"], "id")?;
    let mut image = None;
    let mut active = None;
    loop {
        let msg = rpc.next().await.context("SUBMISSION_UNKNOWN")?;
        let p = &msg["params"];
        if p["threadId"] != tid {
            continue;
        }
        match msg["method"].as_str().unwrap_or_default() {
            "item/started" | "item/completed" if p["turnId"] == turn => {
                let item = &p["item"];
                match item["type"].as_str() {
                    Some("imageGeneration") => {
                        let key = field(item, "id")?;
                        if msg["method"] == "item/started" {
                            ensure!(active.is_none(), "PROVIDER_FAILED");
                            active = Some(key.to_owned());
                            host.emit(id, json!({"type":"progress","stage":"image_generation"}))?;
                        } else {
                            ensure!(
                                image.is_none() && active.as_deref().is_none_or(|v| v == key),
                                "PROVIDER_FAILED"
                            );
                            image = Some(native_image::decode(item)?);
                        }
                    }
                    Some(
                        "reasoning" | "agentMessage" | "userMessage" | "plan" | "contextCompaction",
                    ) => {}
                    _ => bail!("PERMISSION_DENIED"),
                }
            }
            "turn/completed" if p["turn"]["id"] == turn => {
                ensure!(p["turn"]["status"] == "completed", "PROVIDER_FAILED");
                return host.save_image(id, image.context("UNSUPPORTED")?);
            }
            "error" if p["willRetry"] != true => bail!("PROVIDER_FAILED"),
            _ => {}
        }
    }
}

pub(super) async fn history(exe: &Path, tid: &str, cwd: &Path) -> Result<Vec<V>> {
    let mut rpc = Rpc::open(exe).await?;
    let v = rpc
        .request(
            3,
            "thread/read",
            json!({"threadId":tid,"includeTurns":true}),
        )
        .await?;
    ensure!(
        v["thread"]["id"] == tid
            && Path::new(field(&v["thread"], "cwd")?).canonicalize()? == cwd.canonicalize()?,
        "PERMISSION_DENIED"
    );
    let mut rows = vec![];
    for turn in list(&v["thread"]["turns"]) {
        for item in list(&turn["items"]) {
            let (role, text) = match item["type"].as_str() {
                Some("agentMessage") => (
                    "assistant",
                    item["text"].as_str().unwrap_or_default().to_owned(),
                ),
                Some("userMessage") => (
                    "user",
                    list(&item["content"])
                        .iter()
                        .filter(|v| v["type"] == "text")
                        .filter_map(|v| v["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                _ => continue,
            };
            let mut chars = text.chars().peekable();
            let mut part = 0;
            loop {
                let chunk = chars.by_ref().take(3000).collect::<String>();
                let more = chars.peek().is_some();
                rows.push(json!({"role":role,"text":chunk,"part":part,"continued":more,"updatedAt":turn["startedAt"].as_i64().and_then(|ts|ts.checked_mul(1000))}));
                if !more {
                    break;
                }
                part += 1;
            }
        }
    }
    Ok(rows)
}

#[tokio::test]
async fn stalled_resume_is_definite_before_turn() -> Result<()> {
    let host = Host::open(Path::new(":memory:"), PathBuf::new())?;
    let job = tokio::spawn(std::future::pending::<()>());
    {
        let mut s = host.state.lock().unwrap();
        s.db.execute(
            "INSERT INTO tasks VALUES('task','g','p','s',1,'fp','queued')",
            [],
        )?;
        s.jobs.insert("task".into(), job.abort_handle());
    }
    let error = prepare(
        &host,
        "task",
        "codex_resume",
        "CODEX_RESUME_TIMEOUT",
        0,
        std::future::pending::<Result<()>>(),
    )
    .await
    .unwrap_err();
    let code = public_failure(&error);
    assert_eq!(code, "CODEX_RESUME_TIMEOUT");
    Host::finish(
        &mut host.state.lock().unwrap(),
        "task",
        "failed",
        None,
        Some(code),
    )?;
    let args = json!({"taskId":"task","afterSeq":0});
    let events = host.task("g", "events", &args)?;
    assert_eq!(events["items"][0]["stage"], "codex_resume");
    assert_eq!(events["items"][1]["errorCode"], code);
    assert_eq!(host.task("g", "status", &args)?["errorCode"], code);
    assert_eq!(events["state"], "failed");
    job.abort();
    Ok(())
}
