//! Fixture binaries run inside their own temporary directory. No real provider is used.
use anyhow::{Result, bail};
use serde_json::{Value as V, json};
use snv_vibe::{Host, acp, codex};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::{sleep, timeout};

struct Fixture(PathBuf);
impl Fixture {
    fn setup() -> Result<Self> {
        let dir = std::env::temp_dir().join(network::nonce());
        std::fs::create_dir(&dir)?;
        std::fs::write(dir.join("fixture.mjs"), include_bytes!("fixture.mjs"))?;
        #[cfg(windows)]
        std::fs::write(
            dir.join("peer.cmd"),
            "@echo off\r\nnode \"%~dp0fixture.mjs\" %1\r\n",
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(
                dir.join("peer"),
                "#!/bin/sh\nexec node \"$(dirname \"$0\")/fixture.mjs\" \"$1\"\n",
            )?;
            std::fs::set_permissions(dir.join("peer"), std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self(dir))
    }
    fn exe(&self) -> PathBuf {
        self.0.join(if cfg!(windows) { "peer.cmd" } else { "peer" })
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.exe());
        let _ = std::fs::remove_file(self.0.join("fixture.mjs"));
        let _ = std::fs::remove_file(self.0.join("output.png"));
        let _ = std::fs::remove_dir(&self.0);
    }
}
fn args(tool: &str) -> V {
    json!({"deviceId":"123456789","grantId":"one","revision":"one","toolId":tool,"modelId":"fixture","requestId":network::nonce(),"prompt":"test"})
}
async fn wait_approval(h: &Host) -> Result<String> {
    Ok(timeout(Duration::from_secs(4), async {
        loop {
            if let Some(v) = h.pending().first() {
                return v["token"].as_str().unwrap().to_owned();
            }
            sleep(Duration::from_millis(5)).await
        }
    })
    .await?)
}
async fn events(h: &std::sync::Arc<Host>, g: &V, a: &V) -> Result<V> {
    let mut req = a.clone();
    req["afterSeq"] = json!(0);
    for _ in 0..300 {
        let v = h.handle(g, "events", &req).await?;
        if !matches!(v["state"].as_str(), Some("queued" | "running")) {
            return Ok(v);
        }
        sleep(Duration::from_millis(30)).await;
    }
    bail!("timeout")
}
#[tokio::test]
async fn mock_acp_and_two_native_turns() -> Result<()> {
    let f = Fixture::setup()?;
    let acp = acp::probe(&f.exe()).await?;
    assert_eq!(acp["loadSession"], true);
    assert_eq!(acp["models"].as_array().unwrap().len(), 1);
    assert_eq!(acp["models"][0]["available"], false);
    let models = codex::models(&f.exe()).await?;
    let h = Host::open(Path::new(":memory:"), f.exe())?;
    let g = json!({"id":"one","deviceId":"123456789","recipient":"987654321","toolId":"codex","models":models,"actions":["titles","create","continue","approval"],"projects":[{"path":f.0}],"extra":[{"toolId":"antigravity","actions":["titles"],"models":acp["models"],"projects":[{"path":f.0}]}]});
    let catalog = h.handle(&g, "catalog", &V::Null).await?;
    assert_eq!(catalog["tools"].as_array().unwrap().len(), 2);
    let mut a = args("codex");
    a["projectId"] = h.handle(&g, "projects", &a).await?["items"][0]["projectId"].clone();
    let mut bad = a.clone();
    bad["toolId"] = json!("antigravity");
    assert!(h.handle(&g, "sessions", &bad).await.is_err());
    bad["projectId"] = h.handle(&g, "projects", &bad).await?["items"][0]["projectId"].clone();
    assert!(h.handle(&g, "create", &bad).await.is_err());
    let task = h.handle(&g, "create", &a).await?;
    a["taskId"] = task["taskId"].clone();
    let token = wait_approval(&h).await?;
    assert!(h.decide("wrong", true).is_err());
    h.decide(&token, false)?;
    assert!(h.decide(&token, true).is_err());
    assert_eq!(events(&h, &g, &a).await?["state"], "failed");
    for turn in ["started", "continued"] {
        a["requestId"] = json!(network::nonce());
        let task = h.handle(&g, "create", &a).await?;
        a["taskId"] = task["taskId"].clone();
        h.decide(&wait_approval(&h).await?, true)?;
        let page = events(&h, &g, &a).await?;
        assert_eq!(page["state"], "completed");
        let text = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["text"].as_str())
            .collect::<String>();
        assert_eq!(text, format!("{turn}!"));
        if turn == "continued" {
            assert_eq!(a["sessionId"], page["sessionId"])
        }
        a["sessionId"] = page["sessionId"].clone();
        assert!(a["sessionId"].is_string());
    }
    assert_eq!(
        h.handle(&g, "sessions", &a).await?["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    Ok(())
}
// The child is only our disposable Node fixture. No vendor SDK or CLI is loaded.
#[tokio::test]
async fn mock_agent_approves_once_per_turn_and_revokes_pending() -> Result<()> {
    let f = Fixture::setup()?;
    let mock = snv_vibe::claude::Adapter::new(f.exe(), vec!["mock-agent".to_owned()])?;
    let h = Host::with_adapter(Path::new(":memory:"), PathBuf::new(), Some(mock))?;
    let g = json!({"id":"one","deviceId":"123456789","recipient":"987654321","toolId":"claude","actions":["titles","create","continue"],"models":[{"id":"fixture","available":true}],"projects":[{"path":f.0}]});
    let mut a = args("claude");
    a["projectId"] = h.handle(&g, "projects", &a).await?["items"][0]["projectId"].clone();
    let mut session = V::Null;
    for step in ["turn-one", "turn-two", "cancel", "revoke"] {
        a["requestId"] = json!(network::nonce());
        a["sessionId"] = session.clone();
        let task = h.handle(&g, "create", &a).await?;
        assert_eq!(h.handle(&g, "create", &a).await?, task);
        let token = wait_approval(&h).await?;
        assert_eq!(h.pending().len(), 1);
        assert_eq!(h.pending()[0]["resuming"], step != "turn-one");
        let mut q = a.clone();
        q["taskId"] = task["taskId"].clone();
        q["afterSeq"] = json!(0);
        let pending = h.handle(&g, "events", &q).await?;
        assert_eq!(pending["items"][1]["stage"], "awaiting_approval");
        assert!(!pending.to_string().contains(&token));
        if step == "revoke" {
            h.revoke("one")?;
            assert!(h.handle(&g, "status", &q).await.is_err());
        } else if step == "cancel" {
            assert_eq!(h.handle(&g, "cancel", &q).await?["state"], "cancelled");
            assert_eq!(h.handle(&g, "create", &a).await?["state"], "cancelled");
        } else {
            h.decide(&token, true)?;
            let page = events(&h, &g, &q).await?;
            assert_eq!(page["state"], "completed");
            assert!(
                page["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|item| item["text"] == step)
            );
            if session.is_null() {
                session = page["sessionId"].clone();
            }
            assert!(session.is_string());
            assert_eq!(session, page["sessionId"]);
            assert!(h.handle(&g, "history", &q).await.is_err());
        }
        assert!(h.pending().is_empty());
        assert!(h.decide(&token, true).is_err());
    }
    Ok(())
}
#[tokio::test]
async fn codex_native_image_is_separately_granted_and_approved() -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let f = Fixture::setup()?;
    let mut bytes = vec![];
    {
        let mut enc = png::Encoder::new(&mut bytes, 192, 192);
        enc.set_color(png::ColorType::Rgb);
        enc.set_compression(png::Compression::NoCompression);
        let mut writer = enc.write_header()?;
        writer.write_image_data(&vec![80; 192 * 192 * 3])?;
    }
    assert!(bytes.len() > 2 * 48 * 1024);
    std::fs::write(f.0.join("output.png"), &bytes)?;
    let models = codex::models(&f.exe()).await?;
    let h = Host::open(Path::new(":memory:"), f.exe())?;
    assert_eq!(models.len(), 2);
    let mut g = json!({"id":"one","deviceId":"123456789","recipient":"987654321","toolId":"codex","models":[models[0]],"actions":["titles","create","continue"],"projects":[{"path":f.0,"sessions":[{"id":"native","title":"test"}]}]});
    let mut a = args("codex");
    a["modelId"] = json!("codex:image_generation");
    a["projectId"] = h.handle(&g, "projects", &a).await?["items"][0]["projectId"].clone();
    assert!(h.handle(&g, "create", &a).await.is_err());
    g["models"] = json!([models[1]]);
    let c = h.handle(&g, "catalog", &a).await?;
    assert_eq!(c["tools"][0]["models"][0]["requiresApproval"], true);
    a["sessionId"] = h.handle(&g, "sessions", &a).await?["items"][0]["sessionId"].clone();
    assert!(h.handle(&g, "create", &a).await.is_err());
    a["sessionId"] = V::Null;
    for key in ["deny", "id-only", "other", "failure", "inline"] {
        a["prompt"] = json!(key);
        a["requestId"] = json!(network::nonce());
        let task = h.handle(&g, "create", &a).await?;
        let token = wait_approval(&h).await?;
        assert_eq!(h.pending()[0]["kind"], "codex-image");
        h.decide(&token, key != "deny")?;
        let mut q = a.clone();
        q["taskId"] = task["taskId"].clone();
        let page = events(&h, &g, &q).await?;
        assert!(page["sessionId"].is_null());
        assert!(!page.to_string().contains("forbidden"));
        let list = h.handle(&g, "artifacts", &q).await?;
        if key != "inline" {
            assert_eq!(page["state"], "failed");
            assert_eq!(list["items"], json!([]));
            continue;
        }
        assert_eq!(page["state"], "completed");
        q["artifactId"] = list["items"][0]["artifactId"].clone();
        let mut body = vec![];
        loop {
            let chunk = h.handle(&g, "artifacts", &q).await?;
            body.extend(STANDARD.decode(chunk["base64"].as_str().unwrap())?);
            if chunk["nextOffset"].is_null() {
                break;
            }
            q["offset"] = chunk["nextOffset"].clone();
        }
        assert_eq!(body.len(), bytes.len());
        assert!(body == bytes);
        q["offset"] = json!(-1);
        assert!(h.handle(&g, "artifacts", &q).await.is_err());
        q["offset"] = json!(0);
        h.revoke("one")?;
        assert!(h.handle(&g, "artifacts", &q).await.is_err());
    }
    Ok(())
}

#[tokio::test]
async fn retired_media_grants_cannot_be_listed_or_executed() -> Result<()> {
    let h = Host::open(Path::new(":memory:"), PathBuf::new())?;
    for tool in ["image", "video", "local-model"] {
        let g = json!({"id":"one","deviceId":"123456789","toolId":tool,"models":[{"id":"fixture","available":true}],"actions":["create"],"mediaVersion":"r1","projects":[{"path":"Media"}]});
        let mut a = args(tool);
        assert!(h.handle(&g, "catalog", &a).await.is_err());
        assert!(h.handle(&g, "create", &a).await.is_err());
        let mixed = json!({"id":"one","deviceId":"123456789","toolId":"codex","models":[{"id":"valid","available":true,"capabilities":["text"]},{"id":"fixture","available":true,"capabilities":["image"]}],"actions":["create"],"projects":[{"path":std::env::temp_dir()}],"extra":[g]});
        let result = h.handle(&mixed, "catalog", &a).await?;
        assert_eq!(result["tools"].as_array().unwrap().len(), 1);
        assert_eq!(result["tools"][0]["models"].as_array().unwrap().len(), 1);
        assert_eq!(result["tools"][0]["models"][0]["source"], "builtin");
        assert!(h.handle(&mixed, "projects", &a).await.is_err());
        a["toolId"] = json!("codex");
        a["projectId"] = h.handle(&mixed, "projects", &a).await?["items"][0]["projectId"].clone();
        assert!(h.handle(&mixed, "create", &a).await.is_err());
        assert!(h.pending().is_empty());
    }
    Ok(())
}
