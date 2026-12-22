use anyhow::{Context, Result, ensure};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, model::*, service::RequestContext};
use serde_json::{Value as V, json};
use snv_ipc::*;
use std::time::Duration;
use tokio::sync::Mutex;
#[derive(Clone)]
struct Server {
    listeners:
        std::sync::Arc<Mutex<std::collections::HashMap<String, tokio::task::JoinHandle<()>>>>,
    parent: Option<u32>,
    fake: bool,
    profile: String,
    pipe: std::sync::Arc<Mutex<Option<Client>>>,
    lanes: std::sync::Arc<[Mutex<Option<Client>>;12]>,
}
fn tools() -> Vec<Tool> {
    serde_json::from_str(include_str!("../tools.json")).expect("manifest")
}
fn manifest_for(profile: &str) -> Vec<Tool> {
    if profile == "happy" {
        serde_json::from_str(include_str!("../vibe-tools.json")).expect("Vibe manifest")
    } else {
        tools()
    }
}
fn valid(schema: &V, v: &V) -> bool {
    let Some(map) = v.as_object() else {
        return false;
    };
    schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .all(|k| !v[k.as_str().unwrap()].is_null())
        && map.iter().all(|(k, x)| {
            let p = &schema["properties"][k];
            match p["type"].as_str() {
                Some("string") => x.as_str().is_some_and(|s| {
                    s.len() <= 65536
                        && (!matches!(k.as_str(),"skillName"|"toolName") || (!(v.get("skillName").is_some() && v.get("toolName").is_some()) && s.split(':').count()<=2 && s.split(':').all(|part|part.len()<=100 && part.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric) && part.bytes().all(|b|b.is_ascii_alphanumeric()||b"._-".contains(&b)))))
                        && (k!="reasoningEffort" || (!s.is_empty() && s.len()<=48 && s.bytes().all(|b|b.is_ascii_alphanumeric()||b"_-".contains(&b))))
                        && p["enum"].as_array().is_none_or(|a| a.contains(x))
                        && (p["pattern"].is_null()
                            || s.len() == 9 && s.bytes().all(|c| c.is_ascii_digit()))
                }),
                Some("integer") => x.as_i64().is_some(),
                Some("boolean") => x.is_boolean(),
                Some("object") => x.is_object(),
                Some("array") => x
                    .as_array()
                    .is_some_and(|a| a.len() <= 64 && a.iter().all(V::is_string)),
                _ => false,
            }
        })
}
fn error(code: &str, id: &str) -> V {
    json!({"ok":false,"requestId":id,"error":{"code":code,"message":code,"retryable":false}})
}
// Local pages never queue behind a remote inventory. Remote reads borrow
// an idle pipe. Mutations and subscriptions retain their original lanes.
async fn directory_pipe<T>(lanes: &[Mutex<T>], local: bool) -> tokio::sync::MutexGuard<'_, T> {
    if local { return lanes[4].lock().await; }
    for pipe in &lanes[5..] {
        if let Ok(guard) = pipe.try_lock() { return guard; }
    }
    lanes[1].lock().await
}

#[tokio::test]
async fn directory_isolates_local_and_parallel_peers() {
    let lanes: [Mutex<u32>;12] = Default::default();
    tokio::time::timeout(Duration::from_secs(1), async {
        let _a = directory_pipe(&lanes,false).await;
        let _b = directory_pipe(&lanes,false).await;
        let _c = directory_pipe(&lanes,true).await;
        assert!(lanes[4].try_lock().is_err());
        assert!(lanes[0].try_lock().is_ok());
    }).await.unwrap();
}

// Schema validation is local. Only this branch proves the request never left MCP.
fn invalid_request(name: &str, id: &str) -> V {
    let mut v = error("INVALID_ARGUMENT", id);
    if matches!(name, "snv_vibe_create" | "snv_vibe_dispatch") {
        v["error"]["acceptance"] = json!("rejected");
        v["error"]["requestId"] = json!(id);
    }
    v
}

async fn open_pipe() -> Result<Client> {
    #[cfg(unix)]
    if let Ok(id) = std::env::var("SNV_LAB_ID") {
        ensure!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
        return Ok(tokio::net::UnixStream::connect(format!("/tmp/snv-crud-{id}/test.sock")).await?);
    }
    #[cfg(windows)]
    if let Ok(id) = std::env::var("SNV_LAB_ID") {
        ensure!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
        return Ok(tokio::net::windows::named_pipe::ClientOptions::new()
            .open(format!(r"\\.\pipe\snv-lab-{id}"))?);
    }
    #[cfg(windows)]
    for _ in 0..30 {
        match connect().await {
            Ok(c) => return Ok(c),
            Err(e) if e.downcast_ref::<std::io::Error>().and_then(|v| v.raw_os_error()) == Some(231) =>
                tokio::time::sleep(Duration::from_millis(10)).await,
            Err(_) => break,
        }
    }
    if let Ok(c) = connect().await {
        return Ok(c);
    }
    let exe = std::env::current_exe()?;
    let path = exe.with_file_name(if cfg!(windows) {
        "skillto-n-vibe.exe"
    } else {
        "skillto-n-vibe"
    });
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(path);
    cmd.arg("--background")
        .env_remove("SNV_BINDING")
        .env_remove("SNV_HAPPY_SESSION")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().context("CLIENT_NOT_RUNNING")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        #[cfg(windows)]
    for _ in 0..30 {
        match connect().await {
            Ok(c) => return Ok(c),
            Err(e) if e.downcast_ref::<std::io::Error>().and_then(|v| v.raw_os_error()) == Some(231) =>
                tokio::time::sleep(Duration::from_millis(10)).await,
            Err(_) => break,
        }
    }
    if let Ok(c) = connect().await {
            return Ok(c);
        }
    }
    anyhow::bail!("CLIENT_NOT_RUNNING")
}
#[cfg(windows)]
fn managed_parent() -> Result<u32> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> std::os::windows::io::RawHandle;
        fn GetNamedPipeServerProcessId(
            handle: std::os::windows::io::RawHandle,
            pid: *mut u32,
        ) -> i32;
    }
    let mut input = 0;
    let mut output = 0;
    // Node creates both pipes before spawning the sidecar. Neither PID comes from JSON.
    unsafe {
        ensure!(
            GetNamedPipeServerProcessId(GetStdHandle(-10i32 as u32), &mut input) != 0
                && GetNamedPipeServerProcessId(GetStdHandle(-11i32 as u32), &mut output) != 0,
            "HAPPY_UNTRUSTED"
        );
    }
    ensure!(input != 0 && input == output, "HAPPY_UNTRUSTED");
    Ok(input)
}
#[cfg(target_os = "macos")]
fn managed_parent() -> Result<u32> {
    unsafe extern "C" {
        fn getppid() -> i32;
    }
    let pid = unsafe { getppid() };
    ensure!(pid > 1, "HAPPY_UNTRUSTED");
    Ok(pid as u32)
}
#[cfg(not(any(windows, target_os = "macos")))]
fn managed_parent() -> Result<u32> {
    anyhow::bail!("HAPPY_UNTRUSTED")
}

impl Server {
    async fn request(&self, request: V) -> Result<V> {
        let id = request["requestId"].as_str().unwrap();
        if self.fake {
            let data = match request["tool"].as_str().unwrap() {
                "snv_status" => json!({"fake":true,"signed":true}),
                "snv_devices" => {
                    json!({"fake":true,"devices":[{"deviceId":"123456789","name":"Demo","online":true}]})
                }
                _ => json!({"fake":true,"wouldInvoke":request["tool"],"executed":false}),
            };
            return Ok(json!({"ok":true,"requestId":id,"data":data}));
        }
        let (raw, parent) = match std::env::var("SNV_BINDING") {
            Ok(raw) => (raw, None),
            Err(std::env::VarError::NotPresent)
                if self.profile == "happy" && std::env::var_os("SNV_LAB_ID").is_none() =>
            {
                let ticket = std::env::var("SNV_HAPPY_SESSION").context("HAPPY_UNTRUSTED")?;
                (ticket, Some(self.parent.context("HAPPY_UNTRUSTED")?))
            }
            _ => anyhow::bail!("BINDING_REQUIRED"),
        };
        ensure!(raw.len() == 64, "BINDING_REQUIRED");
        let key = digest(&raw);
        let arrival=std::time::Instant::now();
        let lane=if parent.is_some(){match request["tool"].as_str(){
            Some("snv_vibe_catalog"|"snv_vibe_presence")=>Some(0),
            Some("snv_vibe_projects"|"snv_vibe_sessions"|"snv_vibe_history"|"snv_vibe_artifacts")=>Some(1),
            Some("snv_vibe_decide"|"snv_vibe_cancel")=>Some(2),
            Some("snv_vibe_events"|"snv_vibe_status"|"snv_vibe_snapshot"|"snv_vibe_reconcile")=>Some(3),
            _=>None,
        }}else{None};
        let mut pipe = match lane{
            Some(1)=>directory_pipe(&*self.lanes,request["args"]["local"]==true || request["args"]["grantId"]=="local").await,
            Some(n)=>self.lanes[n].lock().await,None=>self.pipe.lock().await};
        let wait=arrival.elapsed().as_millis();
        let mut request=request;
        if parent.is_some(){request["ipcWaitMs"]=json!(wait);}
        let mut c = match pipe.take() {
            Some(c) => c,
            None => open_pipe().await?,
        };
        let n = nonce();
        let mut hello = json!({"profile":self.profile,"nonce":n});
        if let Some(pid) = parent {
            hello["managedParent"] = json!(pid);
        }
        write(&mut c, &hello).await?;
        let proof = read(&mut c, 2048).await?;
        let challenge = check(&key, "hello", &n, &proof).context("BINDING_REQUIRED")?;
        let server = challenge.as_str().context("BINDING_REQUIRED")?;
        write(&mut c, &sign(&key, "req", server, &request)?).await?;
        let v = check(&key, "res", &n, &read(&mut c, 12 * 1024 * 1024).await?)?;
        *pipe = Some(c);
        Ok(v)
    }
}
impl ServerHandler for Server {
    fn get_info(&self) -> ServerInfo {
        ServerInfo{capabilities:ServerCapabilities::builder().enable_tools().build(),instructions:Some("Use authorized device IDs. Never supply passwords. Check capabilities first. Do not replay uncertain writes.".into()),..Default::default()}
    }
    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParam>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult {
            tools: manifest_for(&self.profile),
            ..Default::default()
        })
    }
    async fn call_tool(
        &self,
        p: CallToolRequestParam,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let name = p.name.to_string();
        let args = V::Object(p.arguments.unwrap_or_default());
        let id = args["requestId"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(nonce);
        let mut result = if !manifest_for(&self.profile)
            .iter()
            .any(|t| t.name == name && valid(&V::Object(t.input_schema.as_ref().clone()), &args))
        {
            invalid_request(&name, &id)
        } else if name == "snv_vibe_subscribe" {
            let sub = args["subscriptionId"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(nonce);
            let mut listeners = self.listeners.lock().await;
            listeners.retain(|_, j| !j.is_finished());
            if let Some(old) = listeners.remove(&sub) {
                old.abort();
            }
            if args["unsubscribe"] != true {
                if listeners.len() >= 16 || !args["taskId"].is_string() || sub.len() > 128 {
                    return Ok(CallToolResult::structured_error(error(
                        "INVALID_ARGUMENT",
                        &id,
                    )));
                }
                let mut server = self.clone();
                server.pipe = Default::default();
                let key = sub.clone();
                let mut query = args.clone();
                let peer = context.peer;
                listeners.insert(sub.clone(),tokio::spawn(async move{
                    let mut seq=query["afterSeq"].as_u64().unwrap_or(0);
                    loop{
                        query["afterSeq"]=json!(seq);
                        let request=json!({"requestId":nonce(),"tool":"snv_vibe_subscribe","args":query});
                        let reply=match tokio::time::timeout(Duration::from_secs(24),server.request(request)).await{
                            Ok(Ok(r))=>r,_=>error("OUTCOME_UNKNOWN","")
                        };
                        let mut payload=if reply["ok"]==true{reply["data"].clone()}else{json!({"taskId":query["taskId"],"error":reply["error"]})};
                        payload["subscriptionId"]=json!(key);
                        let end=reply["ok"]!=true||payload["more"]!=true&&matches!(payload["state"].as_str(),Some("failed"|"cancelled"|"completed"|"unknown"));
                        let next=payload["items"].as_array().and_then(|items|items.last()).and_then(|x|x["seq"].as_u64());
                        if end||next.is_some()||query["eventStream"]==true{
                            if peer.notify_logging_message(LoggingMessageNotificationParam{level:LoggingLevel::Info,logger:Some("snv.vibe".into()),data:payload}).await.is_err()||end{break}
                        }
                        if let Some(n)=next{if n<=seq{break} seq=n;}else{tokio::time::sleep(Duration::from_millis(150)).await;}
                    }
                }));
            }
            json!({"ok":true,"requestId":id,"data":{"subscriptionId":sub,"taskId":args["taskId"]}})
        } else {
            let req = json!({"tool":name,"args":args,"requestId":id});
            match tokio::time::timeout(Duration::from_secs(100), self.request(req)).await {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => error(
                    match e.to_string().as_str() {
                        "HAPPY_UNTRUSTED" => "HAPPY_UNTRUSTED",
                        "BINDING_REQUIRED" => "BINDING_REQUIRED",
                        "CLIENT_NOT_RUNNING" => "CLIENT_NOT_RUNNING",
                        _ => "OUTCOME_UNKNOWN",
                    },
                    &id,
                ),
                Err(_) => error("OUTCOME_UNKNOWN", &id),
            }
        };
        if result["ok"] != true {
            if matches!(name.as_str(),"snv_vibe_create"|"snv_vibe_dispatch"){
                result["error"]["requestId"]=json!(id);
                if result["error"]["acceptance"].is_null(){result["error"]["acceptance"]=json!("unknown");}
            }
            return Ok(CallToolResult::structured_error(result));
        }
        let img = result["data"]
            .as_object_mut()
            .and_then(|d| d.remove("image"));
        let mut out = CallToolResult::structured(result);
        if let Some(i) = img {
            if let (Some(b), Some(t)) = (i["base64"].as_str(), i["mime"].as_str()) {
                out.content.push(Content::image(b, t));
            }
        }
        Ok(out)
    }
}
#[tokio::main]
async fn main() -> Result<()> {
    let a: Vec<_> = std::env::args().collect();
    let profile = a
        .windows(2)
        .find(|v| v[0] == "--profile")
        .map(|v| v[1].clone())
        .unwrap_or("codex".into());
    // Query both pipe owners before Tokio starts its blocking Windows stdin read.
    // A pending read serializes GetNamedPipeServerProcessId on the same handle.
    let parent = if profile == "happy" && std::env::var_os("SNV_HAPPY_SESSION").is_some() {
        managed_parent().ok()
    } else {
        None
    };
    let server = Server {
        parent,
        profile,
        fake: a.iter().any(|s| s == "--fake"),
        pipe: Default::default(),
        lanes:Default::default(),
        listeners: Default::default(),
    };
    server
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
#[test]
fn manifest() {
    let happy = manifest_for("happy");
    assert_eq!(happy.len(), 20);
    for (i, t) in happy.iter().enumerate() {
        let schema = V::Object(t.input_schema.as_ref().clone());
        assert_eq!(schema["properties"]["local"]["type"] == "boolean", i < 3);
    }
    let catalog = V::Object(happy[0].input_schema.as_ref().clone());
    assert!(valid(&catalog, &json!({"local":true})));
    assert!(!valid(&catalog, &json!({"local":"true"})));
    let schema = V::Object(happy[9].input_schema.as_ref().clone());
    let mut args = json!({"deviceId":"123456789","grantId":"g","revision":"g","operation":"capabilities","requestId":"r","toolId":"codex"});
    assert!(valid(&schema, &args));
    args["path"] = json!("/private");
    assert!(!valid(&schema, &args));
    assert!(happy.iter().all(|t| t.name.starts_with("snv_vibe_")));
    assert!(!valid(
        &V::Object(happy[3].input_schema.as_ref().clone()),
        &json!({"deviceId":"123456789","grantId":"g","revision":"g","modelId":"m","toolId":"codex","projectId":"p","prompt":"no requestId"})
    ));
    for t in &happy {
        let schema=V::Object(t.input_schema.as_ref().clone());
        assert_eq!(schema["properties"]["skillName"]["type"]=="string",matches!(t.name.as_ref(),"snv_vibe_create"|"snv_vibe_dispatch"));
        if t.name.as_ref()=="snv_vibe_create" {
            let mut a=json!({"deviceId":"123456789","grantId":"g","revision":"g","modelId":"m","toolId":"codex","projectId":"p","prompt":"task","requestId":"r","skillName":"demo.v1_test-2"});
            assert!(valid(&schema,&a));
            for invalid in ["", "/demo", "../x", "a b", "C:/x"] {
                a["skillName"]=json!(invalid);
                assert!(!valid(&schema,&a));
            }
            a["skillName"]=json!("pdf:pdf");
            a["executionMode"]=json!("agent");
            assert!(valid(&schema,&a));
            let mut extra=a.clone();
            extra["choices"]=json!([{"id":"m"}]);
            assert!(!valid(&schema,&extra));
            for op in ["snv_vibe_create","snv_vibe_dispatch"] {
                let err=invalid_request(op,"original");
                assert_eq!(err["error"],json!({"code":"INVALID_ARGUMENT","message":"INVALID_ARGUMENT","retryable":false,"acceptance":"rejected","requestId":"original"}));
            }
            assert!(error("OUTCOME_UNKNOWN","original")["error"]["acceptance"].is_null());
            a["toolName"]=json!("demo:color");
            assert!(!valid(&schema,&a));
            a.as_object_mut().unwrap().remove("skillName");
            assert!(valid(&schema,&a));
            a["executionMode"]=json!("unsafe");
            assert!(!valid(&schema,&a));
            a["executionMode"]=json!("agent");
            a["skillPath"]=json!("other");
            assert!(!valid(&schema,&a));
        }
        assert_eq!(schema["properties"]["reasoningEffort"]["type"]=="string",matches!(t.name.as_ref(),"snv_vibe_create"|"snv_vibe_dispatch"));
    }
    let t = tools();
    assert_eq!(t.len(), 36);
    assert_eq!(
        t.iter()
            .map(|x| x.name.as_ref())
            .collect::<std::collections::HashSet<_>>()
            .len(),
        36
    );
    let s = V::Object(t[4].input_schema.as_ref().clone());
    assert!(!valid(&s, &json!({"password":"x"})));
    assert!(valid(
        &s,
        &json!({"business":"desktop","deviceId":"123456789"})
    ));
}
