//! Stdio adapter. Its command and cwd are selected locally, never taken from the wire.
use super::*;
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
};

#[derive(Clone)]
pub struct Adapter {
    exe: PathBuf,
    args: Vec<String>,
}
impl Adapter {
    pub fn new(exe: PathBuf, args: Vec<String>) -> Result<Self> {
        ensure!(exe.is_absolute() && exe.is_file(), "UNSUPPORTED");
        Ok(Self { exe, args })
    }
    async fn start(
        &self,
        cwd: &Path,
        input: V,
    ) -> Result<(Child, BufReader<tokio::io::Take<ChildStdout>>)> {
        let mut cmd = Command::new(&self.exe);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        cmd.args(&self.args)
            .current_dir(cwd)
            .env_remove("SNV_BINDING")
            .env_remove("SNV_LAB_ID")
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("ANTHROPIC_AUTH_TOKEN")
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut proc = cmd.spawn()?;
        proc.stdin
            .take()
            .unwrap()
            .write_all(format!("{input}\n").as_bytes())
            .await?;
        let out = BufReader::new(proc.stdout.take().unwrap().take(1024 * 1024));
        Ok((proc, out))
    }
    pub async fn models(&self) -> Result<Vec<V>> {
        tokio::time::timeout(Duration::from_secs(45), async {
            let (mut proc, out) = self
                .start(&std::env::temp_dir(), json!({"op":"models"}))
                .await?;
            let msg: V =
                serde_json::from_str(&out.lines().next_line().await?.context("UNSUPPORTED")?)?;
            ensure!(
                proc.wait().await?.success() && msg["type"] == "models",
                "UNSUPPORTED"
            );
            Ok(list(&msg["models"]).to_vec())
        })
        .await?
    }
    pub async fn decorate(&self,page:&mut V){
        let Some(items)=page["items"].as_array_mut() else{return};
        for row in items{
            if row["toolId"]!="claude" || !row["skills"].is_array(){continue}
            let Some(cwd)=row["path"].as_str() else{continue};
            let Ok(Ok(mut data))=tokio::time::timeout(Duration::from_secs(8),async{
                let (mut proc,out)=self.start(Path::new(cwd),json!({"op":"inventory","agent":true})).await?;
                let data:V=serde_json::from_str(&out.lines().next_line().await?.context("UNSUPPORTED")?)?;
                ensure!(proc.wait().await?.success() && data["type"]=="inventory","UNSUPPORTED");
                Ok::<_,anyhow::Error>(data)
            }).await else{continue};
            data.as_object_mut().unwrap().remove("type");
            row["skills"]=data["skills"].clone();
            row["agentCapabilities"]=data;
        }
    }
    pub(super) async fn run(
        &self,
        host: &Host,
        id: &str,
        cwd: &Path,
        model: &str,
        prompt: &str,
        native: Option<String>,
        persist: bool,
        effort: Option<&str>,agent:bool,skill:Option<&str>,target:Option<&str>,
    ) -> Result<()> {
        let (mut proc, out) = self
            .start(cwd, json!({"op":"create","agent":agent,"skillName":skill,"toolName":target,"model":model,"prompt":prompt,"resume":native,"persist":persist,"reasoningEffort":effort}))
            .await?;
        let mut lines = out.lines();
        let mut started = false;
        while let Some(line) = lines.next_line().await? {
            let v: V = serde_json::from_str(&line)?;
            match v["type"].as_str() {
                Some("blocked") => {
                    let code = match v["code"].as_str() {
                        Some("TOOL_NOT_CALLED")=>"TOOL_NOT_CALLED",
                        Some("TOOL_UNAVAILABLE")=>"TOOL_UNAVAILABLE",
                        Some("SKILL_UNAVAILABLE")=>"SKILL_UNAVAILABLE",
                        Some("CLAUDE_PLUGINS_ACTIVE") => "CLAUDE_PLUGINS_ACTIVE",
                        Some("CLAUDE_TOOLS_ACTIVE") => "CLAUDE_TOOLS_ACTIVE",
                        Some("CLAUDE_MCP_ACTIVE") => "CLAUDE_MCP_ACTIVE",
                        _ => "CLAUDE_ISOLATION_UNVERIFIED",
                    };
                    let mut s = host.state.lock().unwrap();
                    ensure!(s.jobs.contains_key(id), "AUTH_CHANGED");
                    s.notice = Some(json!({"code":code,"id":network::nonce()}));
                    Host::record(
                        &s.db,
                        id,
                        json!({"type":"error","code":code,"retryable":false}),
                    )?;
                    bail!(code)
                }
                Some("started") if !started => {
                    let tid = field(&v, "id")?;
                    ensure!(native.as_deref().is_none_or(|n| n == tid), "AUTH_CHANGED");
                    host.started(id, tid)?;
                    started = true;
                }
                Some("progress") if started && agent=>{
                    let stage=field(&v,"stage")?;
                    ensure!(matches!(stage,"skill.selected"|"tool.started"|"tool.failed"|"tool.completed"|"tool.denied"),"UNSUPPORTED");
                    host.emit(id,json!({"type":"progress","stage":stage,"name":field(&v,"name")?,"toolCallId":field(&v,"toolCallId")?}))?;
                }
                Some("text") if started => {
                    host.emit(id, json!({"type":"text","text":field(&v,"text")?}))?
                }
                Some("completed") if started => {
                    let _ = proc.wait().await?;
                    return Ok(());
                }
                _ => bail!("PROVIDER_FAILED"),
            }
        }
        bail!("OUTCOME_UNKNOWN")
    }
}
