//! Execute the shipped JS gate with a local SDK double and an empty home directory.
use anyhow::{Result, ensure};
use serde_json::{Value as V, json};
use snv_vibe::{Host, claude::Adapter};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::{sleep, timeout};

#[tokio::test]
async fn sdk_gate_empty_plugins_two_turns_and_blocked_initialization() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let home = dir.path();
    fs::create_dir_all(home.join(".local/bin"))?;
    let marker = if cfg!(windows) { "claude.exe" } else { "claude" };
    fs::write(home.join(".local/bin").join(marker), b"offline test marker")?;
    fs::write(
        home.join("isolated-sdk.mjs"),
        include_bytes!("isolated-sdk.mjs"),
    )?;
    let production = include_str!("../adapter/claude.mjs");
    let copy = production.replace("@anthropic-ai/claude-agent-sdk", "./isolated-sdk.mjs");
    ensure!(copy.contains("from \"./isolated-sdk.mjs\"") && !copy.contains("@anthropic-ai"));
    fs::write(home.join("adapter.mjs"), copy)?;
    let wrapper = home.join("offline.mjs");
    fs::write(
        &wrapper,
        r#"
        import {dirname} from "node:path";
        import {fileURLToPath} from "node:url";
        const home=dirname(fileURLToPath(import.meta.url));
        process.env.USERPROFILE=process.env.HOME=home;
        await import("./adapter.mjs");
    "#,
    )?;
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .env_remove("NODE_OPTIONS")
        .output()?;
    let mock = Adapter::new(
        PathBuf::from(String::from_utf8(node.stdout)?.trim()),
        vec![wrapper.to_string_lossy().into_owned()],
    )?;
    let host = Host::with_adapter(Path::new(":memory:"), PathBuf::new(), Some(mock))?;
    let grant = json!({"id":"g","deviceId":"a","recipient":"b","toolId":"claude","models":[{"id":"fixture","available":true}],"actions":["titles","create","continue","approval"],"projects":[{"path":home}]});
    let mut req =
        json!({"deviceId":"a","grantId":"g","revision":"g","toolId":"claude","modelId":"fixture"});
    req["projectId"] =
        host.handle(&grant, "projects", &req).await?["items"][0]["projectId"].clone();
    let mut session = V::Null;
    for (variant, expected) in [
        ("clean", "created"),
        ("clean", "continued"),
        ("plugins", "CLAUDE_PLUGINS_ACTIVE"),
        ("tools", "CLAUDE_TOOLS_ACTIVE"),
        ("mcp", "CLAUDE_MCP_ACTIVE"),
        ("missing", "CLAUDE_ISOLATION_UNVERIFIED"),
        ("early", "CLAUDE_ISOLATION_UNVERIFIED"),
    ] {
        req["sessionId"] = session.clone();
        req["requestId"] = json!(network::nonce());
        req["prompt"] = json!(variant);
        let task = host.handle(&grant, "create", &req).await?;
        let mut q = req.clone();
        q["taskId"] = task["taskId"].clone();
        q["afterSeq"] = json!(0);
        let events = timeout(Duration::from_secs(8), async {
            loop {
                if let Some(r) = host.pending().first() {
                    host.decide(r["token"].as_str().unwrap(), true)?;
                }
                let result = host.handle(&grant, "events", &q).await?;
                if !matches!(result["state"].as_str(), Some("queued" | "running")) {
                    break Ok::<_, anyhow::Error>(result);
                }
                sleep(Duration::from_millis(15)).await;
            }
        })
        .await??;
        let items = events["items"].as_array().unwrap();
        if variant == "clean" {
            assert_eq!(events["state"], "completed");
            assert!(items.iter().any(|e| e["text"] == expected));
            if session.is_null() {
                session = events["sessionId"].clone()
            }
            assert!(session.is_string());
            assert_eq!(session, events["sessionId"]);
        } else {
            assert_eq!(events["state"], "failed");
            assert!(
                items.iter().any(|e| e["type"] == "error"
                    && e["code"] == expected
                    && e["retryable"] == false)
            );
            assert_eq!(host.isolation_notice().unwrap()["code"], expected);
            assert!(!items.iter().any(|e| e["type"] == "text"));
            assert!(!events.to_string().contains("private-"));
            assert!(!events.to_string().contains("NEVER_FORWARD"));
        }
    }
    Ok(())
}
