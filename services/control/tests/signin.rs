use anyhow::{Result, ensure};
use network::{
    DIRECT, LOGIN,
    login::{post, signin_with_identity},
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
async fn login_with_save(
    base: &str,
    issuer: &str,
    key: u8,
    save_session: impl FnOnce(&Value) -> Result<()>,
) -> Result<Value> {
    account_login(base, issuer, "test-subject", key, save_session).await
}

async fn account_login(
    base: &str,
    issuer: &str,
    account: &str,
    key: u8,
    save_session: impl FnOnce(&Value) -> Result<()>,
) -> Result<Value> {
    let mut browser = None;
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        signin_with_identity(base, issuer, "test laptop", |subject| {
            assert_eq!(subject, account);
            Ok(([key; 32], (account == "migrating" || account == "test-subject").then_some([8; 32])))
        }, |url| {
            assert!(reqwest::Url::parse(url)?.query_pairs().any(|(k, v)| k == "prompt" && v == "login"));
            let url = format!("{url}&test_account={account}");
            browser = Some(tokio::spawn(async move {
                let response = reqwest::get(url).await?;
                let status = response.status();
                let body = response.text().await?;
                Ok::<_, reqwest::Error>((status, body))
            }));
            Ok(())
        }, save_session),
    )
    .await?;
    let (status, body) = browser.expect("browser should open").await??;
    assert_eq!(status.is_success(), result.is_ok());
    if result.is_ok() {
        assert!(body.contains("Sign-in complete."));
    } else {
        assert!(body.contains("Sign-in failed."));
        assert!(!body.contains("Sign-in complete."));
    }
    result
}

async fn login(base: &str, issuer: &str, key: u8) -> Result<Value> {
    login_with_save(base, issuer, key, |_| Ok(())).await
}

#[tokio::test]
async fn desktop_sso_and_automatic_registration() -> Result<()> {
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
    let save_error = login_with_save(&base, issuer, 1, |_| {
        anyhow::bail!("test credential storage unavailable")
    })
    .await
    .unwrap_err();
    assert_eq!(save_error.to_string(), "test credential storage unavailable");
    let device = login(&base, issuer, 1).await?;
    let token = device["token"].as_str().unwrap();
    assert_eq!(
        post(&base, "status", token, &json!({})).await?["enabled"],
        true
    );
    for (scope, id) in [
        ("user", json!("test-subject")),
        ("device", device["id"].clone()),
    ] {
        post(
            &base,
            "admin-policy",
            &admin,
            &json!({"type":scope,"id":id,"enabled":true,"policy":LOGIN|DIRECT}),
        )
        .await?;
    }
    assert_eq!(
        post(&base, "status", token, &json!({})).await?["enabled"],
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
        .await?["enabled"],
        true
    );
    post(
        &base,
        "admin-policy",
        &admin,
        &json!({"type":"device","id":device["id"],"enabled":true,"policy":DIRECT}),
    )
    .await?;
    assert!(post(&base, "status", token, &json!({})).await.is_err());
    assert!(
        login(&base, issuer, 1)
            .await
            .unwrap_err()
            .to_string()
            .contains("登录权限已停用")
    );
    assert_eq!(login(&base, issuer, 2).await?["id"], second["id"]);
    post(
        &base,
        "admin-policy",
        &admin,
        &json!({"type":"user","id":"test-subject","enabled":false,"policy":LOGIN}),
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
    let migrated = account_login(&base, issuer, "migrating", 1, |_| Ok(())).await?;
    assert_eq!(migrated["used_account_identity"], true);
    assert_ne!(migrated["id"], device["id"]);
    let again = account_login(&base, issuer, "migrating", 8, |_| Ok(())).await?;
    assert_eq!(again["id"], migrated["id"]);
    assert!(again["used_account_identity"].is_null());
    let other = account_login(&base, issuer, "other", 4, |_| Ok(())).await?;
    assert_ne!(other["id"], device["id"]);
    post(&base, "logout", other["token"].as_str().unwrap(), &json!({})).await?;
    assert!(post(&base, "status", other["token"].as_str().unwrap(), &json!({})).await.is_err());
    let restored = account_login(&base, issuer, "other", 4, |_| Ok(())).await?;
    assert_eq!(restored["id"], other["id"]);
    assert!(account_login(&base, issuer, "third", 4, |_| Ok(())).await.unwrap_err().to_string().contains("绑定其他账号"));
    Ok(())
}
