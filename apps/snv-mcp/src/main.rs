use anyhow::{Context, Result, ensure};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, model::*, service::RequestContext};
use serde_json::{Value as V, json};
use snv_ipc::*;
use std::time::Duration;
use tokio::sync::Mutex;
struct Server {
    fake: bool,
    profile: String,
    pipe: Mutex<Option<Client>>,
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
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().context("CLIENT_NOT_RUNNING")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if let Ok(c) = connect().await {
            return Ok(c);
        }
    }
    anyhow::bail!("CLIENT_NOT_RUNNING")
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
        let raw = std::env::var("SNV_BINDING").context("BINDING_REQUIRED")?;
        ensure!(raw.len() == 64, "BINDING_REQUIRED");
        let key = digest(&raw);
        let mut pipe = self.pipe.lock().await;
        let mut c = match pipe.take() {
            Some(c) => c,
            None => open_pipe().await?,
        };
        let n = nonce();
        write(&mut c, &json!({"profile":self.profile,"nonce":n})).await?;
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
        _: RequestContext<RoleServer>,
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
            error("INVALID_ARGUMENT", &id)
        } else {
            let req = json!({"tool":name,"args":args,"requestId":id});
            match tokio::time::timeout(Duration::from_secs(100), self.request(req)).await {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => error(
                    match e.to_string().as_str() {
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
    let server = Server {
        profile,
        fake: a.iter().any(|s| s == "--fake"),
        pipe: Mutex::new(None),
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
    assert_eq!(happy.len(), 10);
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
