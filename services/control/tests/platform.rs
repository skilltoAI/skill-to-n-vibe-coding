//! Opt-in integration with the real skillto.ai Go fixture, never with a live wallet.
use anyhow::{Context, Result, bail, ensure};
use network::{
    Ticket, agent, link,
    login::{post, signin},
    nonce,
};
use serde_json::{Value as V, json};
use std::{
    env,
    process::{Child, Command},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn text<'a>(v: &'a V, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .context("missing string")
}
fn loopback(base: &str) -> Result<()> {
    let url = reqwest::Url::parse(base)?;
    ensure!(
        url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    );
    Ok(())
}
async fn authenticate(base: &str, issuer: &str, cookie: &str, key: u8) -> Result<V> {
    // Supply the fixture's test session to the authorize endpoint only. No automatic redirects.
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let (result_tx, result_rx) = tokio::sync::oneshot::channel();
    let session = signin(base, issuer, "isolated desktop", [key; 32], |url| {
        let target = reqwest::Url::parse(url)?;
        ensure!(
            target.origin() == reqwest::Url::parse(issuer)?.origin()
                && target.path() == "/oauth2/authorize"
        );
        let cookie = cookie.to_owned();
        tokio::spawn(async move {
            let result = async {
                let response = http
                    .get(target)
                    .header("cookie", cookie)
                    .send()
                    .await
                    .map_err(reqwest::Error::without_url)?;
                ensure!(
                    response.status().is_redirection(),
                    "SSO entry {}",
                    response.status()
                );
                let loc = response
                    .headers()
                    .get("location")
                    .context("no redirect")?
                    .to_str()?;
                ensure!(
                    loc.starts_with("http://127.0.0.1:38179/oidc/callback?"),
                    "unexpected callback"
                );
                ensure!(
                    http.get(loc)
                        .send()
                        .await
                        .map_err(reqwest::Error::without_url)?
                        .status()
                        .is_success()
                );
                Ok::<_, anyhow::Error>(())
            }
            .await;
            let _ = result_tx.send(result);
        });
        Ok(())
    }, |_| Ok(()));
    timeout(Duration::from_secs(40), async {
        let (device, ()) = tokio::try_join!(session, async { result_rx.await? })?;
        Ok::<_, anyhow::Error>(device)
    })
    .await
    .context("fixture did not return an authorization code")?
}
struct Instance {
    base: String,
    admin: String,
    _child: Process,
}
impl Instance {
    async fn start(issuer: &str, wallet: &str, key: &str) -> Result<Self> {
        loopback(issuer)?;
        loopback(wallet)?;
        ensure!(key.len() >= 32);
        let addr = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
        let relay = std::net::UdpSocket::bind("127.0.0.1:0")?.local_addr()?;
        let base = format!("http://{addr}");
        let admin = nonce();
        let child = Process(
            Command::new(
                option_env!("SNV_TEST_RELAY_BINARY")
                    .unwrap_or(env!("CARGO_BIN_EXE_skillto-n-vibe-control")),
            )
            .env("SNV_ADMIN_TOKEN", &admin)
            .env("SNV_DB", ":memory:")
            .env("SNV_HTTP", addr.to_string())
            .env("SNV_BIND", relay.to_string())
            .env("SNV_RELAY", relay.to_string())
            .env("SNV_ISSUER", issuer)
            .env("SNV_WALLET", wallet)
            .env("SNV_WALLET_TOKEN", key)
            .env("NO_PROXY", "127.0.0.1,localhost")
            .spawn()?,
        );
        for _ in 0..50 {
            if reqwest::get(format!("{base}/health")).await.is_ok() {
                return Ok(Self {
                    base,
                    admin,
                    _child: child,
                });
            }
            sleep(Duration::from_millis(80)).await;
        }
        bail!("isolated relay failed to start")
    }
    async fn report(&self) -> Result<V> {
        post(&self.base, "admin-overview", &self.admin, &json!({})).await
    }
    async fn transfer(&self, a: &V, b: &V, route: &str, n: usize) -> Result<()> {
        let tcp = TcpListener::bind("127.0.0.1:0").await?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let entry = listener.local_addr()?;
        let port = tcp.local_addr()?.port();
        let src = text(a, "token")?;
        let dst = text(b, "token")?;
        let service = post(
            &self.base,
            "publish",
            dst,
            &json!({"name":"loopback","protocol":"tcp","port":port,"grantee":a["id"]}),
        )
        .await?;
        let mut req = json!({"target":b["id"],"kind":"forward","service":service["id"],"entry":entry.port(),"route":route});
        if route == "relay" {
            ensure!(post(&self.base, "start", src, &req).await.is_err());
            req["confirm"] = json!(true);
        }
        let ticket: Ticket = serde_json::from_value(post(&self.base, "start", src, &req).await?)?;
        let status = post(&self.base, "status", dst, &json!({})).await?;
        let peer: Ticket = serde_json::from_value(status["tickets"][0].clone())?;
        let auth = nonce();
        let addr = text(a, "relay")?.parse::<std::net::SocketAddr>()?;
        ensure!(addr.ip().is_loopback());
        let (local, remote) = tokio::try_join!(
            link::bounded(addr, text(a, "cert")?, &ticket, true, &auth, b""),
            link::bounded(addr, text(b, "cert")?, &peer, false, &auth, b"")
        )?;
        let exercise = async {
            let mut app = TcpStream::connect(entry).await?;
            let (mut server, _) = tcp.accept().await?;
            let writer = async {
                let chunk = vec![79; 65536];
                let mut remaining = n;
                while remaining > 0 {
                    let count = remaining.min(chunk.len());
                    app.write_all(&chunk[..count]).await?;
                    remaining -= count;
                }
                app.shutdown().await?;
                let mut reply = vec![];
                app.read_to_end(&mut reply).await?;
                ensure!(reply == b"received");
                Ok::<_, anyhow::Error>(())
            };
            let reader = async {
                let mut buf = vec![0; 65536];
                let mut got = 0;
                loop {
                    let len = server.read(&mut buf).await?;
                    if len == 0 {
                        break;
                    }
                    ensure!(buf[..len].iter().all(|x| *x == 79));
                    got += len;
                }
                ensure!(got == n);
                server.write_all(b"received").await?;
                server.shutdown().await?;
                Ok::<_, anyhow::Error>(())
            };
            tokio::try_join!(writer, reader)?;
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! {
            r=timeout(Duration::from_secs(120),exercise)=>r??,
            r=agent::tcp(&local,Some(listener),0)=>bail!("entry ended {r:?}"),
            r=agent::tcp(&remote,None,port)=>bail!("service ended {r:?}"),
        }
        post(&self.base, "stop", src, &json!({"id":ticket.id})).await?;
        post(&self.base, "unpublish", dst, &json!({"id":service["id"]})).await?;
        for _ in 0..60 {
            let report = self.report().await?;
            if report["holds"]
                .as_array()
                .context("holds")?
                .iter()
                .all(|h| h["state"] == "done")
            {
                return Ok(());
            }
            sleep(Duration::from_millis(250)).await;
        }
        bail!("unsettled relay hold")
    }
}

// Reuse the relay's original idempotency keys. All receipts must still match after the hold closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the isolated skillto.ai Go test provider and PostgreSQL wallet"]
async fn platform_roundtrip() -> Result<()> {
    let config = std::fs::read(env::var("SNV_FIXTURE_FILE")?)?;
    let fixture: V = serde_json::from_slice(&config)?;
    let issuer = text(&fixture, "issuer")?;
    let wallet = text(&fixture, "wallet")?;
    let cookie = text(&fixture, "cookie")?;
    let rig = Instance::start(issuer, wallet, text(&fixture, "token")?).await?;
    let a = authenticate(&rig.base, issuer, cookie, 1)
        .await
        .context("device A")?;
    let b = authenticate(&rig.base, issuer, cookie, 2)
        .await
        .context("device B")?;
    ensure!(a["id"] != b["id"]);
    for (route, bytes) in [("direct", 65536), ("relay", 35000000)] {
        rig.transfer(&a, &b, route, bytes).await?;
    }
    ensure!(rig.report().await?["orders"].as_array().unwrap().is_empty());
    Ok(())
}
