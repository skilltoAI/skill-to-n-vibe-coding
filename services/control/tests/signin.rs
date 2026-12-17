use anyhow::{Result, ensure};
use network::{
    DIRECT, LOGIN,
    login::{post, signin},
    nonce,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
async fn login(base: &str, issuer: &str, key: u8) -> Result<Value> {
    tokio::time::timeout(
        Duration::from_secs(10),
        signin(base, issuer, "test laptop", [key; 32], |url| {
            let url = url.to_owned();
            tokio::spawn(async move {
                reqwest::get(url).await.unwrap().error_for_status().unwrap();
            });
            Ok(())
        }),
    )
    .await?
}

#[tokio::test]
async fn desktop_sso_and_device_approval() -> Result<()> {
    let mut provider = Guard(
        Command::new("node")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/issuer.mjs"))
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let mut issuer = String::new();
    BufReader::new(provider.0.stdout.take().unwrap()).read_line(&mut issuer)?;
    let issuer = issuer.trim();
    ensure!(issuer.starts_with("http://127.0.0.1:"));
    let addr = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    let base = format!("http://{addr}");
    let admin = nonce();
    let _service = Guard(
        Command::new(env!("CARGO_BIN_EXE_skillto-n-vibe-control"))
            .env("SNV_ADMIN_TOKEN", &admin)
            .env("SNV_DB", ":memory:")
            .env("SNV_HTTP", addr.to_string())
            .env("SNV_BIND", "127.0.0.1:0")
            .env("SNV_RELAY", "127.0.0.1:4434")
            .env("SNV_ISSUER", issuer)
            .env_remove("SNV_WALLET")
            .env_remove("SNV_WALLET_TOKEN")
            .spawn()?,
    );
    for _ in 0..50 {
        if reqwest::get(format!("{base}/health")).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let device = login(&base, issuer, 1).await?;
    let token = device["token"].as_str().unwrap();
    assert_eq!(
        post(&base, "status", token, &json!({})).await?["approved"],
        false
    );
    for (scope, id) in [
        ("user", json!("test-subject")),
        ("device", device["id"].clone()),
    ] {
        post(
            &base,
            "admin-policy",
            &admin,
            &json!({"type":scope,"id":id,"enabled":true,"policy":LOGIN|DIRECT,"cap":0}),
        )
        .await?;
    }
    assert_eq!(
        post(&base, "status", token, &json!({})).await?["approved"],
        true
    );
    assert_eq!(login(&base, issuer, 1).await?["id"], device["id"]);
    let second = login(&base, issuer, 2).await?;
    assert_ne!(second["id"], device["id"]);
    assert_eq!(
        post(
            &base,
            "status",
            second["token"].as_str().unwrap(),
            &json!({})
        )
        .await?["approved"],
        false
    );
    post(
        &base,
        "admin-policy",
        &admin,
        &json!({"type":"device","id":device["id"],"enabled":true,"policy":DIRECT,"cap":0}),
    )
    .await?;
    assert!(post(&base, "status", token, &json!({})).await.is_err());
    assert!(
        login(&base, issuer, 1)
            .await
            .unwrap_err()
            .to_string()
            .contains("403")
    );
    assert_eq!(login(&base, issuer, 2).await?["id"], second["id"]);
    post(
        &base,
        "admin-policy",
        &admin,
        &json!({"type":"user","id":"test-subject","enabled":false,"policy":LOGIN,"cap":0}),
    )
    .await?;
    assert!(
        login(&base, issuer, 2)
            .await
            .unwrap_err()
            .to_string()
            .contains("403")
    );
    assert!(
        login(&base, issuer, 3)
            .await
            .unwrap_err()
            .to_string()
            .contains("403")
    );
    let data = post(&base, "admin-overview", &admin, &json!({})).await?;
    assert_eq!(data["devices"].as_array().unwrap().len(), 2);
    Ok(())
}
