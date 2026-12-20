//! Non-inference capability probe: never create, load or prompt an ACP session.
use super::*;
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
};
fn command(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    #[cfg(windows)]
    c.creation_flags(0x08000000);
    c.current_dir(std::env::temp_dir())
        .env_remove("SNV_BINDING")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    c
}
fn parse(text: &str) -> Vec<V> {
    let mut rows = vec![];
    for line in text.lines().take(256) {
        let id = line
            .trim()
            .trim_start_matches(['*', '-', '•'])
            .trim()
            .split_whitespace()
            .next()
            .unwrap_or_default();
        if id.len() > 100
            || !["gemini-", "claude-", "gpt-", "gemma-"]
                .iter()
                .any(|p| id.starts_with(p))
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            continue;
        }
        if rows.iter().any(|v: &V| v["id"] == id) {
            continue;
        }
        rows.push(json!({"id":id,"name":id,"mode":"agent","available":false,"evidence":"agy models","capabilities":[]}));
    }
    rows
}
pub async fn probe(exe: &Path) -> Result<V> {
    ensure!(exe.is_absolute() && exe.is_file(), "UNSUPPORTED");
    tokio::time::timeout(Duration::from_secs(14),async{
        let mut child=command(exe).arg("acp").spawn()?;
        let mut input=child.stdin.take().context("UNSUPPORTED")?;
        let init=json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"skillto-n-vibe","version":"1"}}});
        input.write_all(format!("{init}\n").as_bytes()).await?;
        let mut out=BufReader::new(child.stdout.take().context("UNSUPPORTED")?.take(262144)).lines();
        let caps=loop{
            let msg:V=serde_json::from_str(&out.next_line().await?.context("UNSUPPORTED")?)?;
            ensure!(msg["method"].is_null()||msg["id"].is_null(),"UNSUPPORTED");
            if msg["id"]==1{ensure!(msg["result"]["protocolVersion"]==1,"UNSUPPORTED");break msg["result"]["agentCapabilities"].clone()}
        };
        drop(input);let _=child.kill().await;
        let mut list=command(exe).arg("models").stdin(Stdio::null()).spawn()?;
        let mut text=String::new();
        list.stdout.take().context("UNSUPPORTED")?.take(65537).read_to_string(&mut text).await?;
        ensure!(text.len()<=65536 && list.wait().await?.success(),"UNSUPPORTED");
        Ok(json!({"ready":true,"loadSession":caps["loadSession"]==true,"models":parse(&text)}))
    }).await?
}
#[test]
fn safe_list() {
    let items = parse(
        "Models:\n* gemini-pro (current)\nclaude-test\n  user@example.org\n\ngemini-pro\nunknown-key",
    );
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["available"], false);
}
